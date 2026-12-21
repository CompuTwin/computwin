#![cfg(feature = "verilog")]
//! RT-ARCH-814 step 4b.3a: module-scoped constraints in the flat build. A `current_block` body runs
//! once per term and its clauses are repeated over the term's placements; a domain created in a
//! block is `<scope path>:<local name>` flat, and a domain may include the domains of scopes below.
//! Hand-built designs here; the rewritten 2GW and 200MW scripts are checked in
//! `constraint_blocks_designs.rs`.
use fabric_engine::verilog_constraints::prepare;
use fabric_verilog::{
    constraints::*,
    elaborate::*,
    identity::{HierarchyPath, PathSegment},
};
use std::collections::BTreeMap;

/// `(module, [(cell, module)], port width)`; a module with no cells is a leaf part.
type Spec<'a> = (&'a str, &'a [(&'a str, &'a str)], usize);

fn module(cells: &[(&str, &str)], width: usize) -> Module {
    let cells: serde_json::Map<String, serde_json::Value> = cells
        .iter()
        .map(|(name, module)| ((*name).into(), serde_json::json!({ "type": module })))
        .collect();
    let ports = if width == 0 {
        serde_json::json!({})
    } else {
        serde_json::json!({"p": {"direction": "inout", "bits": (0..width).collect::<Vec<_>>()}})
    };
    serde_json::from_value(serde_json::json!({"cells": cells, "ports": ports})).unwrap()
}

fn declaration(name: &str, cells: &[(&str, &str)]) -> ModuleDeclaration {
    ModuleDeclaration {
        name: name.into(),
        blackbox: false,
        source: String::new(),
        parameters: Default::default(),
        cells: cells
            .iter()
            .map(|(cell, _)| CellDeclaration {
                name: (*cell).into(),
                source: String::new(),
                scopes: vec![],
            })
            .collect(),
    }
}

fn walk(
    specs: &BTreeMap<&str, &[(&str, &str)]>,
    module: &str,
    parent: &[PathSegment],
    out: &mut Vec<Instance>,
) {
    for (cell, child) in specs[module] {
        let mut path = parent.to_vec();
        path.push(PathSegment::Instance {
            name: (*cell).into(),
        });
        out.push(Instance {
            path: HierarchyPath(path.clone()),
            parent: HierarchyPath(parent.to_vec()),
            local_name: (*cell).into(),
            module_type: (*child).into(),
            original_module: (*child).into(),
            specification: None,
            source: String::new(),
        });
        walk(specs, child, &path, out);
    }
}

fn design(top: &str, specs: &[Spec]) -> ElaboratedDesign {
    let cells: BTreeMap<&str, &[(&str, &str)]> = specs.iter().map(|s| (s.0, s.1)).collect();
    let mut instances = Vec::new();
    walk(&cells, top, &[], &mut instances);
    ElaboratedDesign {
        terms: None,
        top: top.into(),
        modules: specs
            .iter()
            .map(|(name, cells, width)| ((*name).to_owned(), module(cells, *width)))
            .collect(),
        declarations: specs
            .iter()
            .map(|(name, cells, _)| ((*name).to_owned(), declaration(name, cells)))
            .collect(),
        instances,
        evidence: Evidence {
            profile: "test".into(),
            tool_version: "test".into(),
            inputs: vec![],
            parameters: BTreeMap::new(),
        },
    }
}

/// `design` places `blk` three times; `blk` holds two leaf parts with one pin each.
fn blk_design() -> ElaboratedDesign {
    design(
        "design",
        &[
            ("design", &[("a", "blk"), ("b", "blk"), ("c", "blk")], 0),
            ("blk", &[("u", "leaf"), ("v", "leaf")], 0),
            ("leaf", &[], 1),
        ],
    )
}

/// A hall of two rows of two parts: `design` > `h` (hall) > `r0`, `r1` (row) > `u`, `v` (leaf).
fn hall_design() -> ElaboratedDesign {
    design(
        "design",
        &[
            ("design", &[("h", "hall")], 0),
            ("hall", &[("r0", "row"), ("r1", "row")], 0),
            ("row", &[("u", "leaf"), ("v", "leaf")], 0),
            ("leaf", &[], 1),
        ],
    )
}

fn prepare_script(
    design: &ElaboratedDesign,
    root: &str,
    script: &str,
) -> anyhow::Result<ConstraintSet> {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("design.v"),
        "module design; endmodule",
    )
    .unwrap();
    std::fs::write(
        directory.path().join("design.json"),
        r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"constraints":["constraints.tcl"]}"#,
    )
    .unwrap();
    let script = format!("{root}\n{script}");
    std::fs::write(directory.path().join("constraints.tcl"), &script).unwrap();
    let project =
        fabric_verilog::project::Project::load(directory.path().join("design.json")).unwrap();
    let mut captured = design.clone();
    captured.evidence.inputs =
        vec![fabric_verilog::project::digest(&directory.path().join("constraints.tcl")).unwrap()];
    prepare(&project, &captured, &BTreeMap::new())
}

fn obligation<'a>(
    set: &'a ConstraintSet,
    target: &str,
    property: ConstraintProperty,
) -> &'a ConstraintObligation {
    set.obligations
        .iter()
        .find(|o| o.target == target && o.property == property)
        .unwrap_or_else(|| panic!("no {property:?} obligation on {target}"))
}

const BLOCK: &str = "current_block blk {
    set_property RT_RACK_U 3 [get_cells u]
    set_property RT_ROW [current_block] [get_cells v]
    set d [create_network_domain net]
    set_property RT_REACHABILITY_TERMINALS [get_pins u/p] $d
}";

#[test]
fn one_block_placed_three_times_gets_three_clauses_with_scopes_and_domains() {
    let set = prepare_script(&blk_design(), "", BLOCK).unwrap();
    for placement in ["a", "b", "c"] {
        let rack = obligation(&set, &format!("{placement}/u"), ConstraintProperty::RackU);
        assert_eq!(rack.value, ConstraintValue::Unsigned(3));
        assert_eq!(rack.scope.as_deref(), Some(placement));
        let row = obligation(&set, &format!("{placement}/v"), ConstraintProperty::Row);
        assert_eq!(
            row.value,
            ConstraintValue::CellReferences {
                cells: vec![placement.into()]
            }
        );
        // The domain is named by its scope path and its local name, and lists its terminals.
        let name = format!("{placement}:net");
        assert!(set.domains.contains_key(&name), "{:?}", set.domains.keys());
        let terminals = obligation(&set, &name, ConstraintProperty::ReachabilityTerminals);
        assert_eq!(terminals.kind, ObjectKind::Domain);
        assert_eq!(
            terminals.value,
            ConstraintValue::PinReferences {
                pins: vec![format!("{placement}/u/p")]
            }
        );
        // Origins are the lines of the commands inside the body.
        assert_eq!(rack.origins[0].line, Some(3));
        assert_eq!(set.domains[&name].origins[0].line, Some(5));
    }
    assert_eq!(set.obligations.len(), 9);
    assert_eq!(set.domains.len(), 3);
    // The set serializes and reads back with its scopes.
    let json = serde_json::to_string(&set).unwrap();
    assert_eq!(serde_json::from_str::<ConstraintSet>(&json).unwrap(), set);
}

#[test]
fn a_root_clause_and_a_block_clause_that_disagree_are_one_conflict_naming_both_lines() {
    let error = prepare_script(
        &blk_design(),
        "set_property RT_RACK_U 4 [get_cells b/u]",
        BLOCK,
    )
    .unwrap_err();
    let rejection = error
        .downcast_ref::<fabric_engine::verilog_constraints::ConstraintRejection>()
        .unwrap_or_else(|| panic!("not a typed conflict: {error:#}"));
    assert_eq!(
        rejection.0.class,
        fabric_verilog::constraint_diagnostics::ConstraintFailureClass::ConflictingRequirements
    );
    let text = format!("{error:#}");
    assert!(text.contains("conflicting RT_RACK_U on b/u"), "{text}");
    assert!(text.contains("constraints.tcl:1"), "{text}");
    assert!(text.contains("constraints.tcl:3"), "{text}");
    // Both clauses are attached with their origins.
    assert_eq!(rejection.0.diagnostics[0].obligations.len(), 2);
}

#[test]
fn equal_clauses_from_the_root_and_a_block_merge_their_origins() {
    let set = prepare_script(
        &blk_design(),
        "set_property RT_RACK_U 3 [get_cells b/u]",
        BLOCK,
    )
    .unwrap();
    let rack = obligation(&set, "b/u", ConstraintProperty::RackU);
    let mut lines: Vec<_> = rack.origins.iter().map(|o| o.line).collect();
    lines.sort();
    assert_eq!(lines, vec![Some(1), Some(3)]);
    assert_eq!(
        set.obligations
            .iter()
            .filter(|o| o.target == "b/u" && o.property == ConstraintProperty::RackU)
            .count(),
        1
    );
}

#[test]
fn a_parent_block_and_a_child_block_that_name_one_cell_conflict() {
    let error = prepare_script(
        &hall_design(),
        "",
        "current_block row { set_property RT_RACK_U 1 [get_cells u] }\ncurrent_block hall { set_property RT_RACK_U 2 [get_cells r0/u] }",
    )
    .unwrap_err();
    let text = format!("{error:#}");
    assert!(text.contains("conflicting RT_RACK_U on h/r0/u"), "{text}");
    assert!(text.contains("constraints.tcl:2"), "{text}");
    assert!(text.contains("constraints.tcl:3"), "{text}");
}

const PIECES: &str = "current_block row {
    set d [create_network_domain piece]
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins u/p] [get_pins v/p]] $d
}";

#[test]
fn a_domain_that_includes_two_children_is_their_union_and_the_pieces_vanish() {
    let set = prepare_script(
        &hall_design(),
        "",
        &format!(
            "{PIECES}\ncurrent_block hall {{
    set d [create_network_domain plane]
    set_property RT_REACHABILITY_TERMINALS [concat [get_domains r0:piece] [get_domains r1:piece]] $d
}}"
        ),
    )
    .unwrap();
    // The two row pieces are not domains and carry no obligation; only the hall's claim remains.
    assert_eq!(
        set.domains.keys().collect::<Vec<_>>(),
        vec!["h:plane"],
        "{:?}",
        set.domains.keys()
    );
    let terminals = obligation(&set, "h:plane", ConstraintProperty::ReachabilityTerminals);
    assert_eq!(
        terminals.value,
        ConstraintValue::PinReferences {
            pins: ["h/r0/u/p", "h/r0/v/p", "h/r1/u/p", "h/r1/v/p"]
                .map(String::from)
                .to_vec()
        }
    );
    assert_eq!(
        set.obligations
            .iter()
            .filter(|o| o.kind == ObjectKind::Domain)
            .count(),
        1
    );
    // The rows' pieces alone (nothing includes them) are claims named by their scope.
    let alone = prepare_script(&hall_design(), "", PIECES).unwrap();
    assert_eq!(
        alone.domains.keys().collect::<Vec<_>>(),
        vec!["h/r0:piece", "h/r1:piece"]
    );
}

#[test]
fn a_domain_included_by_two_enclosing_domains_is_an_error() {
    let error = prepare_script(
        &hall_design(),
        "",
        &format!(
            "{PIECES}\ncurrent_block hall {{
    set d [create_network_domain plane]
    set_property RT_REACHABILITY_TERMINALS [concat [get_domains r0:piece] [get_domains r1:piece]] $d
}}
current_block design {{
    set d [create_network_domain site]
    set_property RT_REACHABILITY_TERMINALS [get_domains h/r0:piece] $d
}}"
        ),
    )
    .unwrap_err();
    let text = format!("{error:#}");
    assert!(
        text.contains("h/r0:piece is included by both") && text.contains("at most one"),
        "{text}"
    );
}

#[test]
fn including_a_domain_that_is_not_below_the_block_is_an_error() {
    // The block's own domain.
    let error = prepare_script(
        &hall_design(),
        "",
        "current_block hall {
    set a [create_network_domain a]
    set b [create_network_domain b]
    set_property RT_REACHABILITY_TERMINALS [get_pins r0/u/p] $a
    set_property RT_REACHABILITY_TERMINALS [get_domains a] $b
}",
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("own domain a"), "{error:#}");
    // A scope that is not below: the name does not resolve, so the collection is empty.
    let error = prepare_script(
        &hall_design(),
        "",
        &format!(
            "{PIECES}\ncurrent_block hall {{
    set d [create_network_domain plane]
    set_property RT_REACHABILITY_TERMINALS [get_domains {{../x/r0:piece}}] $d
}}"
        ),
    )
    .unwrap_err();
    assert!(
        format!("{error:#}").contains("at least one target")
            || format!("{error:#}").contains("nonempty"),
        "{error:#}"
    );
}

#[test]
fn a_block_domain_whose_terminals_all_lie_in_one_child_must_be_declared_deeper() {
    let error = prepare_script(
        &hall_design(),
        "",
        "current_block hall {
    set d [create_network_domain solo]
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins r0/u/p] [get_pins r0/v/p]] $d
}",
    )
    .unwrap_err();
    let text = format!("{error:#}");
    assert!(
        text.contains("network domain solo is declared in block"),
        "{text}"
    );
    assert!(
        text.contains("all its terminals lie in its child r0"),
        "{text}"
    );
    assert!(text.contains("declare it in the"), "{text}");
    assert!(text.contains("constraints.tcl:3"), "{text}");
    // Terminals in both rows are owned by the hall.
    prepare_script(
        &hall_design(),
        "",
        "current_block hall {
    set d [create_network_domain both]
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins r0/u/p] [get_pins r1/v/p]] $d
}",
    )
    .unwrap();
}

#[test]
fn a_piece_carries_no_requirement_of_its_own() {
    let error = prepare_script(
        &hall_design(),
        "",
        &format!(
            "{PIECES}\ncurrent_block row {{ set_property RT_MAX_HOP_COUNT 4 [get_domains piece] }}\ncurrent_block hall {{
    set d [create_network_domain plane]
    set_property RT_REACHABILITY_TERMINALS [concat [get_domains r0:piece] [get_domains r1:piece]] $d
}}"
        ),
    )
    .unwrap_err();
    assert!(
        format!("{error:#}").contains("carries no requirement of its own"),
        "{error:#}"
    );
}

#[test]
fn a_script_without_current_block_expands_nothing_and_keeps_root_domains() {
    // Root-declared domains keep their names and the set has no scope anywhere.
    let set = prepare_script(
        &blk_design(),
        "set d [create_network_domain plane0]\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins a/u/p] [get_pins b/u/p]] $d\nset_property RT_RACK_U 2 [get_cells c/v]",
        "",
    )
    .unwrap();
    assert_eq!(set.domains.keys().collect::<Vec<_>>(), vec!["plane0"]);
    assert!(set.obligations.iter().all(|o| o.scope.is_none()));
    assert!(!serde_json::to_string(&set).unwrap().contains("\"scope\""));
}

// ---------------------------------------------------------------------------------------------
// The scoped domains on the term track (step 4b.3b)

/// Two halls of two rows of two parts, each part with one pin: `design` > `h0`, `h1` (hall) >
/// `r0`, `r1` (row) > `u`, `v` (leaf).
fn two_halls_design() -> ElaboratedDesign {
    design(
        "design",
        &[
            ("design", &[("h0", "hall"), ("h1", "hall")], 0),
            ("hall", &[("r0", "row"), ("r1", "row")], 0),
            ("row", &[("u", "leaf"), ("v", "leaf")], 0),
            ("leaf", &[], 1),
        ],
    )
}

/// The domain counts of the term track for `script`, and the pins of the flat expansion of the
/// same script.
fn scoped_domains_of(
    design: &ElaboratedDesign,
    script: &str,
) -> (fabric_engine::build::scoped::DomainStats, usize) {
    use fabric_engine::build::{constraints::Whole, scoped::ScopedDomains, BuildCx};
    let flat = prepare_script(design, "", script).unwrap();
    let flat_pins: usize = flat
        .obligations
        .iter()
        .filter(|o| {
            o.kind == ObjectKind::Domain && o.property == ConstraintProperty::ReachabilityTerminals
        })
        .map(|o| match &o.value {
            ConstraintValue::PinReferences { pins } => pins.len(),
            other => panic!("terminals are pins, not {other:?}"),
        })
        .sum();
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("design.v"),
        "module design; endmodule",
    )
    .unwrap();
    std::fs::write(
        directory.path().join("design.json"),
        r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"constraints":["constraints.tcl"]}"#,
    )
    .unwrap();
    std::fs::write(directory.path().join("constraints.tcl"), script).unwrap();
    let project =
        fabric_verilog::project::Project::load(directory.path().join("design.json")).unwrap();
    let mut evidence = design.evidence.clone();
    evidence.inputs =
        vec![fabric_verilog::project::digest(&directory.path().join("constraints.tcl")).unwrap()];
    let tree = fabric_verilog::block_tree::BlockTree::build(
        &design.top,
        &design.modules,
        &design.declarations,
        usize::MAX,
        usize::MAX,
    )
    .unwrap();
    let blocks = BlockDesign {
        top: design.top.clone(),
        modules: design.modules.clone(),
        declarations: design.declarations.clone(),
        tree,
        nets: fabric_verilog::net_classes::NetClasses::build(&design.top, &design.modules).unwrap(),
        terms: None,
        evidence,
    };
    let evaluated = fabric_engine::build::scoped::evaluate(&project, &blocks).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&evaluated);
    let stats = (*cx.get::<ScopedDomains>(Whole).unwrap()).clone();
    (stats, flat_pins)
}

#[test]
fn the_member_count_of_included_domains_is_the_weighted_sum_and_the_flat_pin_count() {
    let pieces = "current_block row {
    set d [create_network_domain piece]
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins u/p] [get_pins v/p]] $d
}
current_block hall {
    set d [create_network_domain plane]
    set_property RT_REACHABILITY_TERMINALS [concat [get_domains r0:piece] [get_domains r1:piece]] $d
}";
    // Two halls: each hall's plane is a claim (it is placed twice) of four pins.
    let (stats, flat) = scoped_domains_of(&two_halls_design(), pieces);
    assert_eq!(flat, 8);
    assert_eq!(stats.domains, 2, "declarations: row piece and hall plane");
    assert_eq!(stats.own_pins, 2, "the row piece lists two pins");
    assert_eq!(stats.includes, 2, "the hall plane includes two row pieces");
    assert_eq!((stats.piece_domains, stats.piece_instances), (1, 4));
    assert_eq!((stats.claim_domains, stats.claim_instances), (1, 2));
    assert_eq!(stats.members, 8, "two claims of four pins each");

    // The top block includes the two halls' planes: they become pieces and the top owns one claim.
    let site = format!(
        "{pieces}
current_block design {{
    set d [create_network_domain site]
    set_property RT_REACHABILITY_TERMINALS [concat [get_domains h0:plane] [get_domains h1:plane]] $d
}}"
    );
    let (stats, flat) = scoped_domains_of(&two_halls_design(), &site);
    assert_eq!(flat, 8, "one site domain of all eight pins");
    assert_eq!(stats.domains, 3);
    assert_eq!(stats.includes, 4);
    assert_eq!((stats.piece_domains, stats.piece_instances), (2, 6));
    assert_eq!((stats.claim_domains, stats.claim_instances), (1, 1));
    assert_eq!(
        stats.members, 8,
        "the weighted sum equals the flat pin count"
    );
}

// ---------------------------------------------------------------------------------------------
// RT-ARCH-1037: reachability domains are classes of placements.

/// A design of `halls` halls of `racks` racks of one host each, with no instance list (the term
/// track needs none), and the host part that the domain pins name.
fn many_racks_design(halls: usize, racks: usize) -> ElaboratedDesign {
    many_racks_named(halls, racks, |h| format!("h{h}"))
}

/// [`many_racks_design`] with the halls spelled by `hall`.
fn many_racks_named(
    halls: usize,
    racks: usize,
    hall: impl Fn(usize) -> String,
) -> ElaboratedDesign {
    let top: Vec<(String, String)> = (0..halls).map(|h| (hall(h), "hall".to_owned())).collect();
    let hall: Vec<(String, String)> = (0..racks)
        .map(|r| (format!("r{r}"), "rack".to_owned()))
        .collect();
    let rack = [("u".to_owned(), "host".to_owned())];
    fn view(cells: &[(String, String)]) -> Vec<(&str, &str)> {
        cells
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect()
    }
    let (top, hall, rack) = (view(&top), view(&hall), view(&rack));
    let modules = [
        ("design", &top[..], 0),
        ("hall", &hall[..], 0),
        ("rack", &rack[..], 0),
        ("host", &[][..], 1),
    ];
    let mut tree_modules: BTreeMap<String, Module> = BTreeMap::new();
    let mut declarations = BTreeMap::new();
    for (name, cells, width) in modules {
        let mut json = serde_json::to_value(module(cells, width)).unwrap();
        if name == "host" {
            json["attributes"] = serde_json::json!({"rt_spec": "fx.host.v1"});
            json["ports"] = serde_json::json!(
                {"t": {"direction": "inout", "bits": [0]}}
            );
        }
        tree_modules.insert(name.to_owned(), serde_json::from_value(json).unwrap());
        declarations.insert(name.to_owned(), declaration(name, cells));
    }
    ElaboratedDesign {
        terms: None,
        top: "design".into(),
        modules: tree_modules,
        declarations,
        instances: Vec::new(),
        evidence: Evidence {
            profile: "test".into(),
            tool_version: "test".into(),
            inputs: vec![],
            parameters: BTreeMap::new(),
        },
    }
}

/// Run `check` on the build context of `design` with `script` and the host part.
fn with_domains_cx<T>(
    design: &ElaboratedDesign,
    script: &str,
    check: impl FnOnce(&fabric_engine::build::BuildCx<'_>) -> T,
) -> T {
    use fabric_engine::build::BuildCx;
    let directory = tempfile::tempdir().unwrap();
    let specs = serde_json::json!({"format": "computwin.specifications.v1",
        "connectors": [],
        "components": [{"id": "fx.host.v1", "revision": "1", "kind": "computer",
            "source": {"title": "fixture", "reference": "fixture", "revision": "1"},
            "interfaces": {"t": {"direction": "inout", "granularity": "link",
                "binding": {"kind": "fixed", "terminals": ["t"]}, "required": false}},
            "terminals": [{"id": "t", "modes": ["eth"], "connector": "LcDuplex", "logical_index": 0}],
            "modes": [{"id": "eth", "protocol": "ethernet",
                "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}],
            "facts": {}}]});
    std::fs::write(directory.path().join("devices.json"), specs.to_string()).unwrap();
    std::fs::write(
        directory.path().join("design.v"),
        "module design; endmodule",
    )
    .unwrap();
    std::fs::write(directory.path().join("constraints.tcl"), script).unwrap();
    std::fs::write(
        directory.path().join("design.json"),
        serde_json::json!({"format": "computwin.design.v1", "top": "design",
            "sources": ["design.v"], "specifications": ["devices.json"],
            "constraints": ["constraints.tcl"]})
        .to_string(),
    )
    .unwrap();
    let project =
        fabric_verilog::project::Project::load(directory.path().join("design.json")).unwrap();
    let mut evidence = design.evidence.clone();
    evidence.inputs =
        vec![fabric_verilog::project::digest(&directory.path().join("constraints.tcl")).unwrap()];
    let tree = fabric_verilog::block_tree::BlockTree::build(
        &design.top,
        &design.modules,
        &design.declarations,
        usize::MAX,
        usize::MAX,
    )
    .unwrap();
    let blocks = BlockDesign {
        top: design.top.clone(),
        modules: design.modules.clone(),
        declarations: design.declarations.clone(),
        tree,
        nets: fabric_verilog::net_classes::NetClasses::build(&design.top, &design.modules).unwrap(),
        terms: None,
        evidence,
    };
    let evaluated = fabric_engine::build::scoped::evaluate(&project, &blocks).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&evaluated);
    check(&cx)
}

const RACK_DOMAIN: &str = "current_block rack {
    set d [create_network_domain net]
    set_property RT_REACHABILITY_TERMINALS [get_pins u/t] $d
}";

/// Law 1 (RT-ARCH-1037): a domain declared in a module placed 10^6 times is one class of 10^6
/// instances. The set has one class and one declaration whatever the count, no placement is
/// listed, the per-claim shim is not built, and instances are named by counting: the first by
/// descending the runs, any other by its ordinal.
#[test]
fn a_domain_in_a_module_placed_a_million_times_is_one_class() {
    use fabric_engine::build::{
        constraints::Whole,
        domains::{legacy_claims_built, Domains},
    };
    let sizes = [(2usize, 3usize), (1000, 1000)].map(|(halls, racks)| {
        with_domains_cx(&many_racks_design(halls, racks), RACK_DOMAIN, |cx| {
            let set = cx.get::<Domains>(Whole).unwrap();
            assert_eq!(set.classes.len(), 1);
            assert_eq!(set.decls.len(), 1);
            let class = &set.classes[0];
            assert_eq!(class.count, (halls * racks) as u128);
            assert_eq!(class.context.len(), 2);
            // The first instance is the first placement; the last is found by counting.
            assert_eq!(class.first_key, "domain:h0%2Fr0%3Anet");
            let last = set.instance_key(cx, 0, class.count - 1);
            assert_eq!(
                last,
                format!("domain:h{}%2Fr{}%3Anet", halls - 1, racks - 1)
            );
            assert_eq!(set.len(0), 1);
            let at = set.member_at(cx, 0, class.count - 1, 0).unwrap();
            assert_eq!(at, format!("h{}/r{}/u/t", halls - 1, racks - 1));
            assert_eq!(
                set.members(cx, 0, class.count - 1).unwrap(),
                vec![at.clone()]
            );
            let hits = set.locate(cx, &at).unwrap();
            assert_eq!(
                (hits[0].class, hits[0].instance, hits[0].position),
                (0, class.count - 1, 0)
            );
            assert!(set.locate(cx, "h0/r0/u/other").unwrap().is_empty());
            let listed = cx.counters().get("PlacementsOf").map_or(0, |c| c.computes);
            assert_eq!(listed, 0, "no placement is listed");
            (set.classes.len(), set.decls.len(), class.context.len())
        })
    });
    assert_eq!(sizes[0], sizes[1], "the set does not depend on the count");
    assert_eq!(legacy_claims_built(), 0);
}

/// Domains are listed in the order of `fabric_model::path_order::compare_paths` of their places
/// (RT-ARCH-1035), the order the flat validation names its first failure in (the index-aware case,
/// `rows[2]` before `rows[10]`, is `types::domain_order_tests` and the reduced 2GW laws).
#[test]
fn domains_are_in_the_order_of_compare_paths_of_their_places() {
    use fabric_engine::build::{constraints::Whole, domains::Domains};
    with_domains_cx(&many_racks_design(12, 1), RACK_DOMAIN, |cx| {
        let set = cx.get::<Domains>(Whole).unwrap();
        let order = set.unfold_order(cx);
        let mut places: Vec<String> = (0..12).map(|h| format!("h{h}/r0")).collect();
        places.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
        let want: Vec<String> = places
            .iter()
            .map(|p| format!("domain:{}", p.replace('/', "%2F") + "%3Anet"))
            .collect();
        assert_eq!(order, want);
    });
}

/// The member terminals of a class are runs over the cells of the first level, term-relative,
/// whatever the count of instances: a rack row of 1000 racks holds one run.
#[test]
fn the_members_of_a_class_are_runs_not_terminals() {
    use fabric_engine::build::{constraints::Whole, domains::Domains};
    // The domain is declared in the hall and names the host of every rack by pin.
    let pins: Vec<String> = (0..1000).map(|r| format!("[get_pins r{r}/u/t]")).collect();
    let script = format!(
        "current_block hall {{
    set d [create_network_domain row]
    set_property RT_REACHABILITY_TERMINALS [concat {}] $d
}}",
        pins.join(" ")
    );
    with_domains_cx(&many_racks_design(2, 1000), &script, |cx| {
        let set = cx.get::<Domains>(Whole).unwrap();
        assert_eq!(set.classes.len(), 1);
        let runs = set.member_runs(cx, 0).unwrap();
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert_eq!(runs[0].levels.len(), 2);
        assert_eq!(
            (runs[0].levels[0].run.start, runs[0].levels[0].run.end),
            (0, 1000)
        );
        assert_eq!(runs[0].tail, "t");
        assert_eq!(set.len(0), 1000);
    });
}

/// Boxes have a run at every level: a domain declared at the top over every rack of every hall is
/// one box, whatever the counts of halls and racks (3 x 4 and 3 x 40 give the same one row), and
/// the box unfolds to exactly the members of the domain.
#[test]
fn a_domain_over_every_rack_of_every_hall_is_one_box() {
    use fabric_engine::build::{
        constraints::Whole,
        domains::{box_members, member_order, Domains},
    };
    for (halls, racks) in [(3usize, 4usize), (3, 40)] {
        let pins: Vec<String> = (0..halls)
            .flat_map(|h| (0..racks).map(move |r| format!("[get_pins h{h}/r{r}/u/t]")))
            .collect();
        let script = format!(
            "current_block design {{
    set d [create_network_domain site]
    set_property RT_REACHABILITY_TERMINALS [concat {}] $d
}}",
            pins.join(" ")
        );
        with_domains_cx(&many_racks_design(halls, racks), &script, |cx| {
            let set = cx.get::<Domains>(Whole).unwrap();
            assert_eq!(set.classes.len(), 1);
            let runs = set.member_runs(cx, 0).unwrap();
            assert_eq!(runs.len(), 1, "{halls}x{racks}: {runs:?}");
            assert_eq!(runs[0].levels.len(), 3, "{halls}x{racks}");
            assert_eq!(
                runs[0]
                    .levels
                    .iter()
                    .map(|h| (h.run.start, h.run.end))
                    .collect::<Vec<_>>(),
                vec![(0, halls as u32), (0, racks as u32), (0, 1)]
            );
            let mut unfolded = box_members(cx, &runs[0].levels, &runs[0].tail);
            unfolded.sort_by(|a, b| member_order(a, b));
            assert_eq!(unfolded, set.members(cx, 0, 0).unwrap());
            assert_eq!(unfolded.len(), halls * racks);
        });
    }
}
