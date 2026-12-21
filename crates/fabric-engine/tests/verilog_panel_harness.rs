#![cfg(feature = "verilog")]
//! RT-ARCH-105 schema 2 multi-segment legs: a harness branch that mates a panel
//! front face hands its leg over at that panel face port. Panel composition then
//! carries the leg through the panel's authored shuffle and its binary patch to
//! a device, as one logical connection whose first segment is the assembly.
//!
//! Fixture: RT-ARCH-188's `LEG_ON_PANEL` design over the configured
//! designer-shuffle parts (no vendor identity claimed). Harness strand map:
//! a0->b1, a1->b2, a2->b0, a3->b3. `.b({host[3], af})` binds b0..b2 to panel
//! front f0..f2 and b3 to the server. Panel wiring mapping [1, 2, 0] joins front
//! fi to back b(mapping[i]); back ab[i] patches to pairs[i].edge_switch.
use serde_json::Value;
use std::collections::BTreeSet;

#[path = "support/designer_panel.rs"]
mod designer_panel;
use designer_panel::{designer_project, LEG_ON_PANEL};

fn compile(design: &str) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    let project = designer_project(design);
    crate::phys::build(
        &project
            .path()
            .join("examples/designs/designer-shuffle/design.v"),
    )
}

type Leg = (String, String, Vec<String>, fabric_model::Length);

fn legs(model: &crate::phys::PhysicalTestBuild) -> BTreeSet<Leg> {
    model
        .fabric
        .connections
        .iter()
        .filter(|c| c.segment_cable_ids.iter().any(|s| s == "rack/harness"))
        .map(|c| {
            (
                c.src_path.clone(),
                c.dst_path.clone(),
                c.segment_cable_ids.clone(),
                c.length_nm.unwrap(),
            )
        })
        .collect()
}

/// Hand-written oracle from the strand map, the panel mapping and the patches
/// (harness 3000 mm, each patch 1000 mm).
fn oracle() -> BTreeSet<Leg> {
    let hop = |lane: u32, pair: u32| {
        (
            format!("rack/leaf/l{lane}"),
            format!("rack/pairs[{pair}]/edge_switch/panel"),
            vec![
                "rack/harness".to_owned(),
                format!("rack/pairs[{pair}]/patch"),
            ],
            fabric_model::Length::from_cm(400).unwrap(),
        )
    };
    // a0->b1=f1->back 2; a1->b2=f2->back 0; a2->b0=f0->back 1; a3->b3=server.
    [
        hop(0, 2),
        hop(1, 0),
        hop(2, 1),
        (
            "rack/leaf/l3".to_owned(),
            "rack/server/nic0".to_owned(),
            vec!["rack/harness".to_owned()],
            fabric_model::Length::from_cm(300).unwrap(),
        ),
    ]
    .into_iter()
    .collect()
}

#[test]
fn harness_leg_hands_over_at_a_panel_face_and_composes_through_the_panel() {
    let model = compile(LEG_ON_PANEL).unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(legs(&model), oracle());
    // Composed legs keep their identities only in segment_cable_ids.
    assert!(model
        .fabric
        .connections
        .iter()
        .filter(|c| c.segment_cable_ids.len() > 1)
        .all(|c| c.cable_name.is_none()));
    let value = serde_json::to_value(&model.fabric.cable_assemblies).unwrap();
    assert_eq!(value.as_array().unwrap().len(), 1);
    let binds: Vec<Value> = value[0]["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["termination"]["bind_port"].clone())
        .collect();
    assert_eq!(
        binds,
        [
            "rack/leaf/l0",
            "rack/panel_a/f0",
            "rack/panel_a/f1",
            "rack/panel_a/f2",
            "rack/server/nic0"
        ]
    );
    // The DSL proves each hop: the assembly is the first segment and hands
    // over at the panel face its strand map carries.
    let hops = fabric_model::cable_assembly::assembly_hops(
        &model.fabric,
        &fabric_model::breakout::CheckedConnectorCatalog::select_builtin().unwrap(),
    )
    .unwrap();
    let handovers: BTreeSet<(String, String, usize, fabric_model::Length)> = hops
        .iter()
        .flat_map(|(index, hops)| {
            let connection = &model.fabric.connections[*index];
            hops.iter().map(move |hop| {
                (
                    connection.src_path.clone(),
                    hop.panel_port.clone(),
                    hop.segment_index,
                    hop.length,
                )
            })
        })
        .collect();
    assert_eq!(
        handovers,
        [
            ("rack/leaf/l0", "rack/panel_a/f1"),
            ("rack/leaf/l1", "rack/panel_a/f2"),
            ("rack/leaf/l2", "rack/panel_a/f0")
        ]
        .into_iter()
        .map(|(src, panel)| (
            src.to_owned(),
            panel.to_owned(),
            0,
            fabric_model::Length::from_cm(300).unwrap()
        ))
        .collect()
    );
}

const MIXED_PANEL_CONTRACT: &str = r#"
create_network_domain packet
set_property RT_REACHABILITY_TERMINALS [get_pins rack/server/uplink] [get_domains packet]
set p [create_plane derived]
set_property RT_PLANE_FROM_DOMAIN [get_domains packet] $p
set_property RT_PLANE_ELEMENTS [get_lanes rack/harness -index 1] $p
set q [create_plane listed]
set_property RT_PLANE_ELEMENTS [get_lanes rack/harness -index 0] $q
set c [create_contract mixed]
set_property RT_CONTRACT_PLANES [concat $p $q] $c
set_property RT_CONTRACT_DISJOINT {switch lane} $c
set_property RT_CONTRACT_SEVERITY warning $c
"#;

#[test]
fn a_derived_plane_keeps_its_listed_panel_harness_lane_after_detachment() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{analyze_contracts, compose_saved_contracts, ClosureRule},
    };
    use std::fs;

    let project = designer_project(LEG_ON_PANEL);
    let root = project.path().join("examples/designs/designer-shuffle");
    let manifest = root.join("design.json");
    let contract = root.join("constraints-isolation.tcl");
    let mut input: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    input["constraints"] = serde_json::json!(["constraints-isolation.tcl"]);
    let script = MIXED_PANEL_CONTRACT;
    fs::write(&manifest, input.to_string()).unwrap();
    fs::write(&contract, script).unwrap();
    let flat = crate::phys::build(&manifest).unwrap();
    assert_eq!(legs(&flat), oracle());
    let expected = flat.isolation_constraints();
    let analyses = analyze_contracts(
        &flat.components,
        &flat.constraints(),
        &flat.fabric,
        ClosureRule::Claim,
    )
    .unwrap();
    let [analysis] = analyses.as_slice() else {
        panic!("the authored mixed contract");
    };
    assert!(analysis.plane_elements["listed"]
        .contains(&("switch".to_owned(), "rack/pairs[2]/edge_switch".to_owned())));
    assert!(!expected.findings.is_empty());

    fs::write(&manifest, input.to_string()).unwrap();
    let count = model_store::flat_expansions_on_this_thread();
    let output = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&manifest, output.path(), Default::default(), false)
            .unwrap();
    assert!(sealed.seal.graph.is_none());
    assert_eq!(sealed.checks.producer.plane_contracts, expected.contracts);
    assert_eq!(sealed.checks.producer.isolation_findings, expected.findings);

    // This changes only the list on the derived plane. A reader that ignored it would accept.
    fs::write(
        &contract,
        script.replace(
            "get_lanes rack/harness -index 1",
            "get_lanes rack/harness -index 99",
        ),
    )
    .unwrap();
    input.as_object_mut().unwrap().remove("resource_budgets");
    fs::write(&manifest, input.to_string()).unwrap();
    let bad_dir = tempfile::tempdir().unwrap();
    let native =
        model_store::physical::build_archive(&manifest, bad_dir.path(), Default::default(), false)
            .err()
            .unwrap();
    assert!(format!("{native:#}").contains("99"), "{native:#}");

    drop(project);
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(compose_saved_contracts(&saved).unwrap(), Some(expected));
    assert_eq!(model_store::flat_expansions_on_this_thread(), count);
}

#[test]
fn top_block_lane_selection_keeps_the_physical_plane_and_rejects_other_scopes() {
    use fabric_engine::{model_store, verilog_isolation::compose_saved_contracts};
    use std::fs;

    let project = designer_project(LEG_ON_PANEL);
    let root = project.path().join("examples/designs/designer-shuffle");
    let manifest = root.join("design.json");
    let contract = root.join("constraints-isolation.tcl");
    let mut input: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    input["constraints"] = serde_json::json!(["constraints-isolation.tcl"]);
    fs::write(&manifest, input.to_string()).unwrap();
    fs::write(&contract, MIXED_PANEL_CONTRACT).unwrap();
    let expected = crate::phys::build(&manifest)
        .unwrap()
        .isolation_constraints();
    let scoped = MIXED_PANEL_CONTRACT.replace(
        "set_property RT_PLANE_ELEMENTS [get_lanes rack/harness -index 1] $p",
        "current_block design {\n\
             set_property RT_PLANE_ELEMENTS [get_lanes rack/harness -index 1] [get_planes derived]\n\
         }",
    );

    fs::write(&manifest, input.to_string()).unwrap();
    fs::write(&contract, &scoped).unwrap();
    let count = model_store::flat_expansions_on_this_thread();
    let output = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&manifest, output.path(), Default::default(), false)
            .unwrap();
    assert!(sealed.seal.graph.is_none());
    assert_eq!(sealed.checks.producer.plane_contracts, expected.contracts);
    assert_eq!(sealed.checks.producer.isolation_findings, expected.findings);

    let foreign = scoped.replace(
        "current_block design {\nset_property RT_PLANE_ELEMENTS [get_lanes rack/harness -index 1]",
        "set leaked [get_lanes rack/harness -index 1]\ncurrent_block design {\nglobal leaked\nset_property RT_PLANE_ELEMENTS $leaked",
    );
    assert_ne!(foreign, scoped);
    fs::write(&contract, foreign).unwrap();
    let bad_dir = tempfile::tempdir().unwrap();
    let wrong_scope =
        model_store::physical::build_archive(&manifest, bad_dir.path(), Default::default(), false)
            .err()
            .unwrap();
    assert!(format!("{wrong_scope:#}")
        .contains("a member of RT_PLANE_ELEMENTS must be an object of the current_block body"));

    drop(project);
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(compose_saved_contracts(&saved).unwrap(), Some(expected));
    assert_eq!(model_store::flat_expansions_on_this_thread(), count);
}

#[test]
fn panel_composed_harness_round_trips_and_rejects_forged_hops() {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use fabric_engine::physical_routes::diagnose_physical_routes;
    use rusqlite::Connection;
    use std::sync::Arc;

    let model = compile(LEG_ON_PANEL).unwrap();
    model.assert_round_trip();
    let base_fabric = serde_json::to_value(&model.fabric).unwrap();
    let forge = |edit: &dyn Fn(&mut Value), expected: &str| {
        let mut forged = base_fabric.clone();
        edit(&mut forged);
        let forged_def: fabric_model::FabricDef = serde_json::from_value(forged).unwrap();
        let error = format!(
            "{:#}",
            diagnose_physical_routes(Arc::new(forged_def))
                .err()
                .unwrap()
        );
        assert!(
            error.contains(expected),
            "expected {expected:?}, got {error}"
        );
    };
    let leg = |fabric: &Value, src: &str| {
        fabric["connections"]
            .as_array()
            .unwrap()
            .iter()
            .position(|c| c["src_path"] == src)
            .unwrap()
    };
    // The assembly moved to the middle of a composed leg.
    forge(
        &|fabric| {
            let i = leg(fabric, "rack/leaf/l0");
            fabric["connections"][i]["segment_cable_ids"]
                .as_array_mut()
                .unwrap()
                .reverse();
            fabric["connections"][i]["segment_cable_ids"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!("rack/pairs[0]/patch"));
        },
        "must be the first or last segment",
    );
    // A composed leg shorter than its assembly.
    forge(
        &|fabric| {
            let i = leg(fabric, "rack/leaf/l1");
            fabric["connections"][i]["length_nm"] = serde_json::json!(2_000_000_000u64);
        },
        "is shorter than its cable assembly rack/harness",
    );
    // A branch rebound off the panel face no longer hands over at a panel.
    forge(
        &|fabric| {
            let terminal = &mut fabric["cable_assemblies"][0]["terminals"][2]["termination"];
            terminal["bind_port"] = serde_json::json!("rack/leaf/l3");
            terminal["lane_ports"] = serde_json::json!(["rack/leaf/l3"]);
        },
        "which is not a panel face port",
    );

    let copy = model.clone_archive();
    {
        let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        let changed = db
            .execute("DELETE FROM physical_fact WHERE collection = 'cables'", [])
            .unwrap();
        assert!(changed > 0);
    }
    assert!(physical::open_archive(copy.path()).is_err());
}

#[test]
fn a_panel_handover_without_its_binary_remainder_is_rejected() {
    // Panel back ab[0] is left unpatched: the hop through f2 dangles.
    let design = LEG_ON_PANEL.replace(
        "designer_shuffle_patch patch(.a(ab[i]), .b(edge_ports[i]));",
        "if (i > 0) begin: patched designer_shuffle_patch patch(.a(ab[i]), .b(edge_ports[i])); end",
    );
    let error = match compile(&design) {
        Ok(_) => panic!("a dangling panel hand-over must be rejected"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains(
            "dangling passive cable path at rack/panel_a/b0; connect the mapped panel face"
        ) || error
            .contains("required physical endpoint rack/pairs[0]/edge_switch/panel is unconnected"),
        "{error}"
    );
}

/// The diagnostic rendering path re-derives each leg's segments from the
/// materialized cables; a hop keeps its assembly identity at its first/last
/// position and its traced binary remainder.
#[test]
fn diagnostic_rendering_keeps_the_assembly_hop_segments() {
    let model = compile(LEG_ON_PANEL).unwrap_or_else(|error| panic!("{error:#}"));
    let view = fabric_engine::materialization::materialize(
        &model.fabric,
        fabric_model::MaterializeDefaults::default(),
    )
    .unwrap();
    let diagnostic =
        fabric_engine::physical_routes::diagnose_physical_routes_with_materialized_segments(
            model.fabric.clone(),
            &view,
        )
        .unwrap_or_else(|error| panic!("{error:#}"));
    let fabric = diagnostic.fabric_for_diagnostic_rendering();
    let rendered: BTreeSet<Leg> = fabric
        .connections
        .iter()
        .filter(|c| c.segment_cable_ids.iter().any(|s| s == "rack/harness"))
        .map(|c| {
            (
                c.src_path.clone(),
                c.dst_path.clone(),
                c.segment_cable_ids.clone(),
                c.length_nm.unwrap(),
            )
        })
        .collect();
    assert_eq!(rendered, oracle());
}

/// The generic route validator (used by diagnostic rendering for any source
/// fabric, not only re-derived persisted models) proves each hop's binary
/// remainder itself: exact membership, medium and total length.
#[test]
fn route_validation_rejects_forged_hop_remainders() {
    let model = compile(LEG_ON_PANEL).unwrap_or_else(|error| panic!("{error:#}"));
    let view = fabric_engine::materialization::materialize(
        &model.fabric,
        fabric_model::MaterializeDefaults::default(),
    )
    .unwrap();
    let rejects = |edit: &dyn Fn(&mut fabric_model::FabricDef), expected: &str| {
        let mut fabric = model.fabric.clone();
        edit(&mut fabric);
        let error = match fabric_engine::physical_routes::diagnose_physical_routes_with_materialized_segments(
            fabric, &view,
        ) {
            Ok(_) => panic!("forged hop remainder accepted: {expected}"),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            error.contains(expected),
            "expected {expected:?}, got {error}"
        );
    };
    let leg = |fabric: &mut fabric_model::FabricDef, src: &str| {
        fabric
            .connections
            .iter()
            .position(|c| c.src_path == src)
            .unwrap()
    };
    // Exact total length: assembly (300 cm) plus the patch (100 cm).
    rejects(
        &|fabric| {
            let i = leg(fabric, "rack/leaf/l0");
            fabric.connections[i].length_nm = Some(fabric_model::Length::from_nm(4010000000));
        },
        "leg length 4.01 m is not cable assembly rack/harness (3 m) plus its exact binary remainder",
    );
    // Declared remainder must be the traced one.
    rejects(
        &|fabric| {
            let i = leg(fabric, "rack/leaf/l0");
            fabric.connections[i].segment_cable_ids[1] = "rack/pairs[0]/patch".into();
        },
        "declared segment IDs must be the exact unordered physical route membership",
    );
    // The remainder carries the leg's medium.
    rejects(
        &|fabric| {
            for connector in &mut fabric.connectors {
                if connector.authored_cable_id.as_deref() == Some("rack/pairs[2]/patch") {
                    connector.medium = Some(fabric_model::CableMedium::Copper);
                }
            }
        },
        "binary remainder after cable assembly rack/harness changes medium or two-strand pair",
    );
}

#[test]
fn repeated_block_members_preserve_the_named_panel_closure_after_detachment() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{compose_saved_contracts, isolation_closed_owner_attempts},
    };
    use std::fs;

    let doubled = LEG_ON_PANEL.replace("shuffle_rack rack();", "shuffle_rack west(), east();");
    let project = designer_project(&doubled);
    let root = project.path().join("examples/designs/designer-shuffle");
    let manifest = root.join("design.json");
    let script = root.join("constraints-isolation.tcl");
    let mut input: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    input["constraints"] = serde_json::json!(["constraints-isolation.tcl"]);
    fs::write(&manifest, input.to_string()).unwrap();
    let first = r#"
set p [create_plane projected]
set q [create_plane witness]
set_property RT_PLANE_ELEMENTS [get_cells {west/pairs[2]/edge_switch}] $q
set c [create_contract exact]
set_property RT_CONTRACT_PLANES [get_planes -glob *] $c
set_property RT_CONTRACT_DISJOINT {switch crossbar cable lane} $c
set_property RT_CONTRACT_SEVERITY warning $c
"#;
    let local = r#"
set p [get_planes projected]
set_property RT_PLANE_ELEMENTS [get_lanes PREFIXharness -index 0] $p
set_property RT_PLANE_ELEMENTS [get_cables -assembly PREFIXharness] $p
set_property RT_PLANE_ELEMENTS [get_crossbars {PREFIXpairs[2]/edge_switch}] $p
set_property RT_PLANE_ELEMENTS [get_cells {PREFIXpairs[0]/uplink}] $p
"#;
    let literal = format!(
        "{first}{}{}",
        local.replace("PREFIX", "west/"),
        local.replace("PREFIX", "east/")
    );
    fs::write(&script, &literal).unwrap();
    let expected = crate::phys::build(&manifest)
        .unwrap()
        .isolation_constraints();
    assert!(expected
        .findings
        .iter()
        .any(|finding| { finding.element.as_deref() == Some("west/pairs[2]/edge_switch") }));
    let record = &expected.contracts[0];
    assert!(record
        .plane_switches
        .keys()
        .any(|path| path.starts_with("east/")));
    assert!(record
        .plane_switches
        .keys()
        .any(|path| path.starts_with("west/")));

    let scoped = format!(
        "{first}\ncurrent_block shuffle_rack {{\n{}\n}}\n",
        local.replace("PREFIX", "")
    );
    fs::write(&script, &scoped).unwrap();

    fs::write(&manifest, input.to_string()).unwrap();
    let flats = model_store::flat_expansions_on_this_thread();
    let attempts = isolation_closed_owner_attempts();
    let out = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive_with(
        &manifest,
        out.path(),
        Default::default(),
        false,
        model_store::physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(sealed.seal.graph.is_none());
    assert_eq!(sealed.checks.producer.plane_contracts, expected.contracts);
    assert_eq!(sealed.checks.producer.isolation_findings, expected.findings);

    let bad = scoped.replace("get_lanes harness -index 0", "get_lanes harness -index 93");
    fs::write(&script, &bad).unwrap();
    let bad_dir = tempfile::tempdir().unwrap();
    let term = format!(
        "{:#}",
        model_store::physical::build_archive(&manifest, bad_dir.path(), Default::default(), false)
            .err()
            .unwrap()
    );
    assert!(term.contains("assembly") && term.contains("93"), "{term}");

    project.close().unwrap();
    assert!(!manifest.exists());
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let mut saved = model_store::physical::load_primary(&db).unwrap();
    let capture = &saved.producer["constraint_evaluation"];
    let owner = capture["blocks"]
        .as_object()
        .unwrap()
        .values()
        .find(|block| block["definition"] == "shuffle_rack")
        .unwrap();
    assert_eq!(owner["placements"], "2");
    let clauses = owner["obligations"].as_array().unwrap();
    assert_eq!(clauses.len(), 4);
    assert!(clauses
        .iter()
        .all(|clause| clause["obligation"]["target"] == "projected"));
    assert!(clauses.iter().all(|clause| clause["obligation"]["origins"]
        .as_array()
        .is_some_and(|origins| origins.len() == 1)));

    assert_eq!(compose_saved_contracts(&saved).unwrap(), Some(expected));
    let blocks = saved.producer.get_mut("constraint_evaluation").unwrap()["blocks"]
        .as_object_mut()
        .unwrap();
    let owner = blocks
        .values_mut()
        .find(|block| block["definition"] == "shuffle_rack")
        .unwrap();
    owner["placements"] = "1".into();
    assert_eq!(compose_saved_contracts(&saved).unwrap(), None);
    assert_eq!(model_store::flat_expansions_on_this_thread(), flats);
    assert_eq!(
        isolation_closed_owner_attempts(),
        attempts,
        "an explicit west-only member cannot be replicated in east"
    );
}

#[test]
fn repeated_panel_scope_preserves_direct_then_natural_passive_report_order() {
    check_panel_crossings(true, false);
}

#[test]
fn declared_domain_reaches_three_nics_through_two_port_panel_edges() {
    check_panel_crossings(false, false);
}

#[test]
fn nested_panel_scopes_fold_routes_in_both_path_orders() {
    check_panel_crossings(true, true);
}

fn check_panel_crossings(use_switch_ring: bool, nested: bool) {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            compose_saved_contracts, compose_saved_contracts_without_lane_sharing,
            isolation_placed_route_rows, IsolationFindingKind,
        },
    };
    use std::fs;

    let mut work = Vec::new();
    for copies in [1, 2, 4] {
        let (hdl, scopes) = if nested {
            let panel = designer_panel::declared_panel_hdl(2, use_switch_ring);
            let (rack, pair) = panel.rsplit_once("module design;").unwrap();
            let alternate = pair.replace("begin: racks", "begin: rows");
            assert_ne!(pair, alternate);
            let hdl = format!(
                "{rack}\nmodule scope_pair;{pair}\nmodule alternate_pair;{alternate}\n \
                 module design;\n \
                 genvar i; for (i = 1; i < {}; i = i + 10) begin : sites\n \
                     if (((i / 10) % 2) == 0) begin : west scope_pair pair(); end\n \
                     else begin : east alternate_pair pair(); end\n \
                 end\nendmodule\n",
                1 + copies * 10,
            );
            let scopes = (0..copies)
                .flat_map(|i| {
                    let (site, racks) = if i % 2 == 0 {
                        ("west", "racks")
                    } else {
                        ("east", "rows")
                    };
                    [2, 10].map(|rack| {
                        format!("sites[{}]/{site}/pair/{racks}[{rack}]/rack/", 1 + 10 * i)
                    })
                })
                .collect::<Vec<_>>();
            (hdl, scopes)
        } else {
            (
                designer_panel::declared_panel_hdl(copies as usize, use_switch_ring),
                (0..copies)
                    .map(|i| format!("racks[{}]/rack/", 2 + 8 * i))
                    .collect(),
            )
        };
        let count = scopes.len() as u64;
        let project = designer_project(&hdl);
        let root = project.path().join("examples/designs/designer-shuffle");
        let manifest = root.join("design.json");
        let tcl = root.join("constraints-isolation.tcl");
        let mut input: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        input["constraints"] = serde_json::json!(["constraints-isolation.tcl"]);
        fs::write(&manifest, input.to_string()).unwrap();

        let prefix = designer_panel::DOMAIN_AND_PLANES;
        let body = designer_panel::PLANE_ELEMENTS;
        let mut literal = prefix.to_owned();
        for scope in &scopes {
            literal.push_str(&body.replace("PREFIX", scope));
        }
        fs::write(&tcl, literal).unwrap();
        let independent = crate::phys::build(&manifest).unwrap();
        let disclosures = independent.checks.producer.clone();
        let scope = fabric_engine::native_reachability_scope_contract(&independent.fabric).unwrap();
        let (graph, _dir) =
            fabric_verify::generators::build_graph_from_def_with_scope(&independent.fabric, scope)
                .unwrap();
        use fabric_verify::design_validation::{with_design_validation, DesignCheckInputs};
        let (expected_checks, _) = with_design_validation(
            DesignCheckInputs {
                fabric: &independent.fabric,
                producer: &disclosures,
            },
            graph,
            Default::default(),
            |report| Ok(serde_json::json!(report.into_display_report()?.checks())),
        )
        .unwrap();
        let expected = independent.isolation_constraints();
        let mut lexical = scopes.clone();
        lexical.sort_unstable();
        let ordered: Vec<_> = lexical
            .iter()
            .map(|p| format!("{p}pairs[2]/uplink"))
            .chain(scopes.iter().map(|p| format!("{p}pairs[2]/patch")))
            .collect();
        let crossings: Vec<_> = expected
            .findings
            .iter()
            .filter(|row| row.kind == IsolationFindingKind::CrossingLink)
            .map(|row| row.assembly.last().unwrap().clone())
            .collect();
        assert_eq!(crossings, ordered, "independent writer crossing order");
        let cuts: Vec<_> = expected
            .findings
            .iter()
            .filter(|row| row.kind == IsolationFindingKind::SingleFailure)
            .filter_map(|row| row.element.as_ref())
            .filter(|name| name.ends_with("/pairs[2]/uplink") || name.ends_with("/pairs[2]/patch"))
            .cloned()
            .collect();
        assert_eq!(cuts, ordered, "independent writer failure order");
        let record = &expected.contracts[0];
        assert_eq!(record.endpoints, 3 * count);
        assert_eq!(
            record
                .cuts
                .iter()
                .filter(|row| row.element.ends_with("/pairs[2]/patch"))
                .map(|row| row.pairs_affected)
                .collect::<Vec<_>>(),
            vec![2; count as usize]
        );

        fs::write(
            &tcl,
            format!(
                "{prefix}\ncurrent_block shuffle_rack {{{}}}\n",
                body.replace("PREFIX", "")
            ),
        )
        .unwrap();

        fs::write(&manifest, input.to_string()).unwrap();
        let flat = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let before = isolation_placed_route_rows();
        let sealed = model_store::physical::build_archive(
            &root.join("design.json"),
            out.path(),
            Default::default(),
            false,
        )
        .unwrap();
        let source_rows = isolation_placed_route_rows() - before;
        assert!(sealed.seal.graph.is_none());
        assert_eq!(sealed.checks.producer.plane_contracts, expected.contracts);
        assert_eq!(
            sealed.checks.producer.isolation_findings, expected.findings,
            "complete ordered source panel report"
        );
        assert_eq!(
            serde_json::json!(sealed.checks.report.checks()),
            expected_checks,
            "complete ordered graph and design checks"
        );
        if !use_switch_ring && count == 2 {
            // Keep every terminal physically cabled. Put both exits of the NIC
            // fanout on an internal loop, disconnecting it from the panel network.
            let source = root.join("design.v");
            let cut = hdl
                .replace(".b(fanout_ports[0])", ".b(fabric_ports[3])")
                .replace(
                    "to_fanout(.a(fabric_ports[3])",
                    "to_fanout(.a(fanout_ports[0])",
                );
            assert_ne!(cut, hdl);
            fs::write(&source, cut).unwrap();
            let bad_dir = tempfile::tempdir().unwrap();
            let failure = model_store::physical::build_archive(
                &manifest,
                bad_dir.path(),
                Default::default(),
                false,
            )
            .err()
            .unwrap();
            use fabric_engine::verilog_resolution::ResolutionFailure;
            assert!(
                matches!(
                    failure.downcast_ref::<ResolutionFailure>(),
                    Some(ResolutionFailure::Infeasible(_))
                ),
                "missing structured rejection: {failure:#}"
            );
            let diagnostic = format!("{failure:#}");
            assert!(diagnostic.contains("unreachable"), "{diagnostic}");
        }
        project.close().unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(serde_json::json!(saved.checks), expected_checks);
        let before = isolation_placed_route_rows();
        assert_eq!(
            compose_saved_contracts(&saved).unwrap().as_ref(),
            Some(&expected)
        );
        let saved_rows = isolation_placed_route_rows() - before;
        let before = isolation_placed_route_rows();
        assert_eq!(
            compose_saved_contracts_without_lane_sharing(&saved).unwrap(),
            Some(expected)
        );
        assert_eq!(
            isolation_placed_route_rows() - before,
            if nested {
                8 * count as usize
            } else {
                work.first().map_or(source_rows, |one: &[usize; 2]| one[0]) * count as usize
            }
        );
        assert_eq!(model_store::flat_expansions_on_this_thread(), flat);
        work.push([source_rows, saved_rows]);
    }
    assert!(work[0][0] > 0);
    let expected = if nested { [8, 8] } else { work[0] };
    assert_eq!(
        work,
        vec![expected; 3],
        "panel route materialization follows relative ownership"
    );
}
