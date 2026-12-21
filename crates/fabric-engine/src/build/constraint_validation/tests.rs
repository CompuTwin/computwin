use super::*;
use fabric_model::normalized::{Cell, Term};
use fabric_verilog::specification::{BoundQuantity, Quantity, Scalar, Unit};

fn mk_bound(id: &str, kind: &str, power_mw: Option<u64>) -> Arc<BoundSpecification> {
    let mut bound: BoundSpecification = serde_json::from_value(serde_json::json!({
        "specification": {
            "id": id,
            "revision": "1",
            "kind": kind,
            "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
        },
        "facts": {},
        "modes": {},
        "cable": null,
        "numa": null,
    }))
    .unwrap();
    if let Some(mw) = power_mw {
        bound.specification.facts.power = Some(Quantity {
            value: Scalar::Literal { literal: mw },
            unit: Unit::Milliwatts,
        });
        bound.specification.facts.power_basis = Some(fabric_model::power::PowerBasis::Configured);
        bound.facts.insert(
            "power".into(),
            BoundQuantity {
                value: Some(mw),
                unit: Unit::Milliwatts,
            },
        );
    }
    Arc::new(bound)
}

#[test]
fn power_budgets_set_target_folds_in_o_1_without_listing_placements() {
    // Build a synthetic Model with `N = 64` identical racks under root, targeted by a PathSet!
    let n = 64usize;
    let root = TermKey(0);
    let rack_term = TermKey(1);
    let srv_term = TermKey(2);

    let mut terms = BTreeMap::new();
    terms.insert(
        root,
        Term {
            label: "design".into(),
            variant_of: None,
            reason: None,
        },
    );
    terms.insert(
        rack_term,
        Term {
            label: "pod".into(),
            variant_of: None,
            reason: None,
        },
    );
    terms.insert(
        srv_term,
        Term {
            label: "srv".into(),
            variant_of: None,
            reason: None,
        },
    );

    let mut cells = BTreeMap::new();
    cells.insert(
        root,
        (0..n)
            .map(|i| Cell {
                name: format!("racks[{i}]"),
                child: rack_term,
                specification: Some("fx.rack.v1".into()),
                original_module: "pod".into(),
                source: String::new(),
            })
            .collect(),
    );
    cells.insert(
        rack_term,
        vec![Cell {
            name: "unit".into(),
            child: srv_term,
            specification: Some("fx.srv.v1".into()),
            original_module: "srv".into(),
            source: String::new(),
        }],
    );

    let model = Model {
        terms,
        placements: Vec::new(),
        placement_counts: BTreeMap::from([
            (root, 1),
            (rack_term, n as u128),
            (srv_term, n as u128),
        ]),
        variant_contexts: BTreeMap::new(),
        contexts: Default::default(),
        context_overrides: Vec::new(),
        rows: BTreeMap::new(),
        cells,
        placement_overrides: Vec::new(),
        root,
        root_facts: BTreeMap::new(),
        present: BTreeSet::new(),
        orders: BTreeMap::new(),
        ranks: BTreeMap::new(),
        components_indexed: false,
    };

    let srv_spec = mk_bound("fx.srv.v1", "computer", Some(500));
    let rack_spec = mk_bound("fx.rack.v1", "rack", None);
    let bound_of = |t: TermKey| -> Result<Option<Arc<BoundSpecification>>> {
        Ok(match t {
            x if x == srv_term => Some(Arc::clone(&srv_spec)),
            x if x == rack_term => Some(Arc::clone(&rack_spec)),
            _ => None,
        })
    };

    // Create PathSet SetRefs matching `racks[*]` and `racks[*]/unit` via PathSets!
    let (inv, _slots) = saved_cell_inventory(&model).unwrap();
    let mut target_paths = fabric_verilog::constraints_paths::PathSets::of_kind_at(
        &inv,
        root.0,
        fabric_verilog::constraints_pattern::Pattern::regexp(r"^racks\[[0-9]+\]$").unwrap(),
        fabric_verilog::constraints_paths::Kind::Cell,
        u64::MAX,
    )
    .unwrap();
    let target_set = fabric_verilog::constraints::SetRef {
        kind: ObjectKind::Cell,
        digest: target_paths.digest(),
        mode: fabric_verilog::constraints::SetMode::Regexp,
        pattern: r"^racks\[[0-9]+\]$".into(),
        scope: root.0,
    };
    let mut value_paths = fabric_verilog::constraints_paths::PathSets::of_kind_at(
        &inv,
        root.0,
        fabric_verilog::constraints_pattern::Pattern::regexp(r"^racks\[[0-9]+\]/unit$").unwrap(),
        fabric_verilog::constraints_paths::Kind::Cell,
        u64::MAX,
    )
    .unwrap();
    let value_set = fabric_verilog::constraints::SetRef {
        kind: ObjectKind::Cell,
        digest: value_paths.digest(),
        mode: fabric_verilog::constraints::SetMode::Regexp,
        pattern: r"^racks\[[0-9]+\]/unit$".into(),
        scope: root.0,
    };

    let clauses = vec![
        AuthoredPowerClause {
            terms: vec![root],
            property: P::PowerMembers,
            kind: ObjectKind::Cell,
            target: None,
            target_set: Some(target_set.clone()),
            value: ConstraintValue::CellReferences { cells: Vec::new() },
            value_sets: vec![value_set],
            origin: "test.tcl:1".into(),
            obligation: None,
        },
        AuthoredPowerClause {
            terms: vec![root],
            property: P::MaxPowerMilliwatts,
            kind: ObjectKind::Cell,
            target: None,
            target_set: Some(target_set),
            value: ConstraintValue::Unsigned(600),
            value_sets: Vec::new(),
            origin: "test.tcl:2".into(),
            obligation: None,
        },
    ];

    let (assessments, membership) = derive_power_budgets(&model, &clauses, &bound_of).unwrap();
    assert_eq!(assessments.len(), 1);
    assert_eq!(assessments[0].scope, "racks[0]");
    assert_eq!(assessments[0].placements, n as u64);
    assert_eq!(assessments[0].used_milliwatts, 500);
    assert_eq!(assessments[0].effective_cap_milliwatts, 600);
    assert!(membership.scopes.contains_key("racks[0]"));
}

#[test]
fn designator_validation_detects_missing_forged_and_board_tampers() {
    let root = TermKey(0);
    let board_term = TermKey(1);
    let part_term = TermKey(2);
    let mut terms = BTreeMap::new();
    terms.insert(
        root,
        Term {
            label: "design".into(),
            variant_of: None,
            reason: None,
        },
    );
    terms.insert(
        board_term,
        Term {
            label: "board".into(),
            variant_of: None,
            reason: None,
        },
    );
    terms.insert(
        part_term,
        Term {
            label: "ic".into(),
            variant_of: None,
            reason: None,
        },
    );
    let cells = BTreeMap::from([
        (
            root,
            vec![Cell {
                name: "b0".into(),
                child: board_term,
                specification: Some("fx.board.v1".into()),
                original_module: "board".into(),
                source: String::new(),
            }],
        ),
        (
            board_term,
            vec![Cell {
                name: "u0".into(),
                child: part_term,
                specification: Some("fx.ic.v1".into()),
                original_module: "ic".into(),
                source: String::new(),
            }],
        ),
    ]);
    let mut model = Model {
        terms,
        placements: Vec::new(),
        placement_counts: BTreeMap::from([(root, 1), (board_term, 1), (part_term, 1)]),
        variant_contexts: BTreeMap::new(),
        contexts: Default::default(),
        context_overrides: Vec::new(),
        rows: BTreeMap::from([(
            RowKey {
                term: board_term,
                table: Table::ReferenceDesignators,
                key: "u0".into(),
            },
            serde_json::json!({"designator": "U1", "board": ""}),
        )]),
        cells,
        placement_overrides: Vec::new(),
        root,
        root_facts: BTreeMap::new(),
        present: BTreeSet::new(),
        orders: BTreeMap::new(),
        ranks: BTreeMap::new(),
        components_indexed: false,
    };
    let board_spec = mk_bound("fx.board.v1", "board", None);
    let ic_spec = mk_bound("fx.ic.v1", "computer", None);
    let bound_of = |t: TermKey| -> Result<Option<Arc<BoundSpecification>>> {
        Ok(match t {
            x if x == board_term => Some(Arc::clone(&board_spec)),
            x if x == part_term => Some(Arc::clone(&ic_spec)),
            _ => None,
        })
    };
    let authored = vec![AuthoredDesignator {
        terms: vec![root],
        target: Some("b0/u0".into()),
        target_set: None,
        designator: "U1".into(),
    }];

    validate_designators(&model, Some(&authored), &bound_of).unwrap();

    let missing_part_binding = |term| {
        if term == part_term {
            Ok(None)
        } else {
            bound_of(term)
        }
    };
    let error = validate_designators(&model, Some(&authored), &missing_part_binding).unwrap_err();
    assert!(error
        .to_string()
        .contains("reference designator U1 names non-bound part u0"));

    // Tamper 1: mutate designator
    let mut t1 = model.clone();
    t1.rows.insert(
        RowKey {
            term: board_term,
            table: Table::ReferenceDesignators,
            key: "u0".into(),
        },
        serde_json::json!({"designator": "U2", "board": ""}),
    );
    assert!(validate_designators(&t1, Some(&authored), &bound_of).is_err());

    // Tamper 2: mutate board to null
    let mut t2 = model.clone();
    t2.rows.insert(
        RowKey {
            term: board_term,
            table: Table::ReferenceDesignators,
            key: "u0".into(),
        },
        serde_json::json!({"designator": "U1", "board": null}),
    );
    assert!(validate_designators(&t2, Some(&authored), &bound_of).is_err());

    // Tamper 3: delete row
    let mut t3 = model.clone();
    t3.rows.clear();
    assert!(validate_designators(&t3, Some(&authored), &bound_of).is_err());

    // Tamper 4: forge extra row
    model.rows.insert(
        RowKey {
            term: board_term,
            table: Table::ReferenceDesignators,
            key: "u0_fake".into(),
        },
        serde_json::json!({"designator": "U9", "board": ""}),
    );
    assert!(validate_designators(&model, Some(&authored), &bound_of).is_err());
}

#[test]
fn o_terms_scaling_n4_vs_n64_constant_work_zero_listings() {
    let listings_before = crate::build::expand::placement_listings();
    let flat_before = crate::model_store::flat_expansions_on_this_thread();

    let run_case = |n: usize| -> (usize, usize, u64) {
        let root = TermKey(0);
        let rack_term = TermKey(1);
        let board_term = TermKey(2);
        let srv_term = TermKey(3);

        let terms = BTreeMap::from([
            (
                root,
                Term {
                    label: "design".into(),
                    variant_of: None,
                    reason: None,
                },
            ),
            (
                rack_term,
                Term {
                    label: "rack".into(),
                    variant_of: None,
                    reason: None,
                },
            ),
            (
                board_term,
                Term {
                    label: "board".into(),
                    variant_of: None,
                    reason: None,
                },
            ),
            (
                srv_term,
                Term {
                    label: "srv".into(),
                    variant_of: None,
                    reason: None,
                },
            ),
        ]);
        let mut cells = BTreeMap::new();
        cells.insert(
            root,
            (0..n)
                .map(|i| Cell {
                    name: format!("racks[{i}]"),
                    child: rack_term,
                    specification: Some("fx.rack.v1".into()),
                    original_module: "rack".into(),
                    source: String::new(),
                })
                .collect::<Vec<_>>(),
        );
        cells.insert(
            rack_term,
            vec![Cell {
                name: "brd".into(),
                child: board_term,
                specification: Some("fx.board.v1".into()),
                original_module: "board".into(),
                source: String::new(),
            }],
        );
        cells.insert(
            board_term,
            vec![Cell {
                name: "u0".into(),
                child: srv_term,
                specification: Some("fx.srv.v1".into()),
                original_module: "srv".into(),
                source: String::new(),
            }],
        );

        let model = Model {
            terms,
            placements: Vec::new(),
            placement_counts: BTreeMap::from([
                (root, 1),
                (rack_term, n as u128),
                (board_term, n as u128),
                (srv_term, n as u128),
            ]),
            variant_contexts: BTreeMap::new(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            rows: BTreeMap::from([(
                RowKey {
                    term: board_term,
                    table: Table::ReferenceDesignators,
                    key: "u0".into(),
                },
                serde_json::json!({"designator": "U1", "board": ""}),
            )]),
            cells,
            placement_overrides: Vec::new(),
            root,
            root_facts: BTreeMap::new(),
            present: BTreeSet::new(),
            orders: BTreeMap::new(),
            ranks: BTreeMap::new(),
            components_indexed: false,
        };

        let rack_spec = mk_bound("fx.rack.v1", "rack", None);
        let board_spec = mk_bound("fx.board.v1", "board", None);
        let srv_spec = mk_bound("fx.srv.v1", "computer", Some(450));
        let bound_of = |t: TermKey| -> Result<Option<Arc<BoundSpecification>>> {
            Ok(match t {
                x if x == rack_term => Some(Arc::clone(&rack_spec)),
                x if x == board_term => Some(Arc::clone(&board_spec)),
                x if x == srv_term => Some(Arc::clone(&srv_spec)),
                _ => None,
            })
        };

        let work = crate::build::designators::check_with_work(&model, &|t| {
            Ok(bound_of(t)?.is_some_and(|b| {
                b.specification.kind == fabric_verilog::specification::ComponentKind::Board
            }))
        })
        .unwrap();
        let authored_desig = vec![AuthoredDesignator {
            terms: vec![board_term],
            target: Some("u0".into()),
            target_set: None,
            designator: "U1".into(),
        }];
        validate_designators(&model, Some(&authored_desig), &bound_of).unwrap();

        let (inv, _slots) = saved_cell_inventory(&model).unwrap();
        let mut target_paths = fabric_verilog::constraints_paths::PathSets::of_kind_at(
            &inv,
            root.0,
            fabric_verilog::constraints_pattern::Pattern::regexp(r"^racks\[[0-9]+\]$").unwrap(),
            fabric_verilog::constraints_paths::Kind::Cell,
            u64::MAX,
        )
        .unwrap();
        let target_set = fabric_verilog::constraints::SetRef {
            kind: ObjectKind::Cell,
            digest: target_paths.digest(),
            mode: fabric_verilog::constraints::SetMode::Regexp,
            pattern: r"^racks\[[0-9]+\]$".into(),
            scope: root.0,
        };
        let mut value_paths = fabric_verilog::constraints_paths::PathSets::of_kind_at(
            &inv,
            root.0,
            fabric_verilog::constraints_pattern::Pattern::regexp(r"^racks\[[0-9]+\]/brd/u0$")
                .unwrap(),
            fabric_verilog::constraints_paths::Kind::Cell,
            u64::MAX,
        )
        .unwrap();
        let value_set = fabric_verilog::constraints::SetRef {
            kind: ObjectKind::Cell,
            digest: value_paths.digest(),
            mode: fabric_verilog::constraints::SetMode::Regexp,
            pattern: r"^racks\[[0-9]+\]/brd/u0$".into(),
            scope: root.0,
        };
        let power_clauses = vec![
            AuthoredPowerClause {
                terms: vec![root],
                property: P::PowerMembers,
                kind: ObjectKind::Cell,
                target: None,
                target_set: Some(target_set.clone()),
                value: ConstraintValue::CellReferences { cells: Vec::new() },
                value_sets: vec![value_set],
                origin: "test.tcl:1".into(),
                obligation: None,
            },
            AuthoredPowerClause {
                terms: vec![root],
                property: P::MaxPowerMilliwatts,
                kind: ObjectKind::Cell,
                target: None,
                target_set: Some(target_set),
                value: ConstraintValue::Unsigned(500),
                value_sets: Vec::new(),
                origin: "test.tcl:2".into(),
                obligation: None,
            },
        ];
        let (assessments, membership) =
            derive_power_budgets(&model, &power_clauses, &bound_of).unwrap();
        assert_eq!(assessments.len(), 1);
        assert_eq!(assessments[0].used_milliwatts, 450);
        (work, membership.scopes.len(), assessments[0].placements)
    };

    let (work_4, scopes_4, pl_4) = run_case(4);
    let (work_64, scopes_64, pl_64) = run_case(64);
    assert_eq!(work_4, work_64);
    assert_eq!(scopes_4, 1);
    assert_eq!(scopes_64, 1);
    assert_eq!(pl_4, 4);
    assert_eq!(pl_64, 64);
    assert_eq!(crate::build::expand::placement_listings(), listings_before);
    assert_eq!(
        crate::model_store::flat_expansions_on_this_thread(),
        flat_before
    );
}

#[test]
fn non_root_pathset_net_run_folds_without_listing() {
    let listings_before = crate::build::expand::placement_listings();
    let flat_before = crate::model_store::flat_expansions_on_this_thread();

    let fold_work = |n: usize| -> usize {
        let root = TermKey(0);
        let block = TermKey(1);
        let child = TermKey(2);
        let mut terms = BTreeMap::from([
            (
                root,
                Term {
                    label: "design".into(),
                    variant_of: None,
                    reason: None,
                },
            ),
            (
                block,
                Term {
                    label: "pod".into(),
                    variant_of: None,
                    reason: None,
                },
            ),
            (
                child,
                Term {
                    label: "leaf".into(),
                    variant_of: None,
                    reason: None,
                },
            ),
        ]);
        let _ = &mut terms;
        let cells = BTreeMap::from([
            (
                root,
                vec![Cell {
                    name: "p0".into(),
                    child: block,
                    specification: None,
                    original_module: "pod".into(),
                    source: String::new(),
                }],
            ),
            (
                block,
                (0..n)
                    .map(|i| Cell {
                        name: format!("r[{i}]"),
                        child,
                        specification: None,
                        original_module: "leaf".into(),
                        source: String::new(),
                    })
                    .collect::<Vec<_>>(),
            ),
        ]);
        let model = Model {
            terms,
            placements: Vec::new(),
            placement_counts: BTreeMap::from([(root, 1), (block, 1), (child, n as u128)]),
            variant_contexts: BTreeMap::new(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            rows: BTreeMap::new(),
            cells,
            placement_overrides: Vec::new(),
            root,
            root_facts: BTreeMap::new(),
            present: BTreeSet::new(),
            orders: BTreeMap::new(),
            ranks: BTreeMap::new(),
            components_indexed: false,
        };
        let (mut inv, slots) = saved_cell_inventory(&model).unwrap();
        inv.terms[child.0 as usize].nets = vec![fabric_verilog::constraints::BlockBus {
            path: "w".into(),
            width: 0,
            offset: 0,
            upto: false,
        }];
        let mut paths = fabric_verilog::constraints_paths::PathSets::of_kind_at(
            &inv,
            block.0,
            fabric_verilog::constraints_pattern::Pattern::regexp(r"^r\[[0-9]+\]/w$").unwrap(),
            fabric_verilog::constraints_paths::Kind::Net,
            u64::MAX,
        )
        .unwrap();
        let set_ref = SetRef {
            kind: ObjectKind::Net,
            digest: paths.digest(),
            mode: fabric_verilog::constraints::SetMode::Regexp,
            pattern: r"^r\[[0-9]+\]/w$".into(),
            scope: block.0,
        };
        let mut arena = SetArena::new();
        let rel = arena.add_ref(&inv, &set_ref, 0, &slots).unwrap().unwrap();
        let mut visited = HashSet::new();
        let mut stack = vec![(rel.digest, String::new())];
        let mut visits = 0usize;
        while let Some((digest, pfx)) = stack.pop() {
            if !visited.insert(digest.clone()) {
                continue;
            }
            visits += 1;
            let v = arena.view(&digest);
            for _tail in &v.tails {
                visits += 1;
            }
            for (run, below) in &v.runs {
                let c_name = model.cells_of(v.term)[run.start as usize].name.clone();
                stack.push((below.clone(), join(&pfx, &c_name)));
            }
        }
        visits
    };

    let work_4 = fold_work(4);
    let work_64 = fold_work(64);
    assert_eq!(work_4, work_64);

    let build_pathset_block = |n: usize| {
        let dir = tempfile::tempdir().unwrap();
        let mode = serde_json::json!({"id": "eth100", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 4}});
        let specs = serde_json::json!({
            "format": "computwin.specifications.v1",
            "components": [
                {
                    "id": "fx.srv.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {"p": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["t0"]}, "required": true}},
                    "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"}],
                    "modes": [mode],
                    "facts": {}
                },
                {
                    "id": "fx.cab.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {
                        "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["t0"]}, "required": true},
                        "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["t1"]}, "required": true}
                    },
                    "terminals": [
                        {"id": "t0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"},
                        {"id": "t1", "logical_index": 1, "modes": ["eth100"], "connector": "LcDuplex"}
                    ],
                    "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                    "modes": [mode],
                    "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
                }
            ]
        });
        std::fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        std::fs::write(
            dir.path().join("design.v"),
            format!(
                r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.cab.v1" *) module cab(inout a, inout b); endmodule
module leaf;
  wire w0, w1;
  srv s0(.p(w0));
  srv s1(.p(w1));
  cab c(.a(w0), .b(w1));
endmodule
module pod;
  genvar i;
  generate for (i = 0; i < {n}; i = i + 1) begin : r
    leaf u();
  end endgenerate
endmodule
module design;
  pod p0();
endmodule
"#
            ),
        )
        .unwrap();
        std::fs::write(
                dir.path().join("constraints.tcl"),
                format!(
                    "current_block leaf {{\n  create_network_domain d\n  set_property RT_REACHABILITY_TERMINALS [concat [get_pins s0/p] [get_pins s1/p]] [get_domains d]\n}}\ncurrent_block pod {{\n  set nets {{}}\n  for {{set i 0}} {{$i < {n}}} {{incr i}} {{\n    lappend nets {{*}}[get_nets [format {{r[%d]/u/w0}} $i]]\n  }}\n  set_property RT_MAX_LENGTH_MM 3000 $nets\n}}\n"
                ),
            )
            .unwrap();
        let entry = dir.path().join("design.json");
        std::fs::write(
            &entry,
            serde_json::json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        crate::model_store::physical::build_archive(
            &entry,
            archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let (_, db) = crate::model_store::physical::open_archive(archive.path()).unwrap();
        crate::model_store::physical::load_primary(&db).unwrap();
    };
    build_pathset_block(4);
    build_pathset_block(16);

    assert_eq!(crate::build::expand::placement_listings(), listings_before);
    assert_eq!(
        crate::model_store::flat_expansions_on_this_thread(),
        flat_before
    );
}

#[test]
fn verify_stored_cable_requirements_bus_net_and_repeated_preferred_mode_tamper() {
    let verify_in_memory = |stored: &StoredModel| -> anyhow::Result<()> {
        let mut lookup = |_scope: TermKey,
                          _chain: &[LocalCell],
                          c_term: TermKey|
         -> anyhow::Result<(String, Option<u64>)> {
            let mut found: Option<(String, Option<u64>)> = None;
            for row in stored.graph.rows("tg_cable_mode") {
                if row[2] != crate::term_graph::Val::Int(i64::from(c_term.0)) {
                    continue;
                }
                let crate::term_graph::Val::Text(mode) = &row[3] else {
                    anyhow::bail!("tg_cable_mode mode is not text");
                };
                let rate = match &row[4] {
                    crate::term_graph::Val::Int(v) => Some(u64::try_from(*v)?),
                    _ => None,
                };
                let pair = (mode.clone(), rate);
                if let Some(prev) = &found {
                    anyhow::ensure!(*prev == pair, "conflicting tg_cable_mode rows");
                } else {
                    found = Some(pair);
                }
            }
            found.with_context(|| format!("missing tg_cable_mode row for {}", c_term.0))
        };
        super::verify_stored(
            stored,
            true,
            false,
            &Default::default(),
            &mut BTreeSet::new(),
            &mut lookup,
        )
    };

    let mode100 = serde_json::json!({"id": "eth100", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 4}});
    let mode400 = serde_json::json!({"id": "eth400", "protocol": "ethernet", "rate_bps": {"literal": 400_000_000_000u64}, "lanes": {"literal": 8}});

    let build_stored_for_verify = |entry: &std::path::Path| -> StoredModel {
        let project = fabric_verilog::project::Project::load(entry).unwrap();
        let (registry, _) = crate::verilog::read_specifications(&project).unwrap();
        let mut elaborator = fabric_verilog::elaborate::Elaborator::default();
        elaborator.omit_index_copies = true;
        let mut blocks = elaborator
            .elaborate_blocks(&project, &Default::default())
            .unwrap();
        blocks.order_term_cells().unwrap();
        let scoped = crate::build::scoped::evaluate(&project, &blocks).unwrap();
        let cx = crate::build::BuildCx::for_compilation(&blocks, &registry)
            .unwrap()
            .with_scoped(&scoped);
        let model = crate::build::term_build::portable_cells(
            &project.root,
            crate::build::term_lower(&cx).unwrap(),
        )
        .unwrap();
        let rel =
            crate::build::term_build::relative_evidence(&project.root, &blocks.evidence).unwrap();
        let mut stored = StoredModel::new(model).unwrap();
        stored.sources = crate::build::term_build::sources(&project, &blocks.evidence, &rel);
        stored.bindings = crate::build::term_build::term_bindings(&cx).unwrap();
        stored.producer.insert(
            crate::model_store::LOCAL_CABLE_MODES_FACT.to_owned(),
            serde_json::Value::Bool(true),
        );
        let link_modes = crate::build::bandwidth::LinkModes::new(&cx).unwrap();
        let local_modes =
            crate::term_graph::folds::LocalCableModePlan::prove(&stored.model, &link_modes).ok();
        let (graph, cable_paths) =
            crate::term_graph::derive::derive_build_graph(&stored, local_modes).unwrap();
        stored.graph = graph;
        crate::term_graph::folds::add_fold_tables(&cx, &stored.model, &mut stored.graph).unwrap();
        crate::build::scoped::evaluation_capture::write(
            &blocks,
            &scoped,
            None,
            None,
            BTreeMap::new(),
            &mut stored,
        )
        .unwrap();
        crate::build::scoped::net_bindings::write(&cx, &scoped, &stored.model, &mut stored.graph)
            .unwrap();
        crate::term_graph::folds::add_cable_modes_of(
            &cx,
            &mut stored,
            &cable_paths,
            None,
            Some(&project.manifest.objectives),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        if crate::model_store::physical::build_archive(
            entry,
            archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .is_ok()
        {
            let (_, db) = crate::model_store::physical::open_archive(archive.path()).unwrap();
            let archived = crate::model_store::physical::load_primary(&db).unwrap();
            for (key, val) in archived.producer {
                stored.producer.entry(key).or_insert(val);
            }
        }
        stored
    };

    // 1. Bus net 2h + scalar net + deleting constrained_net_bindings
    {
        let dir = tempfile::tempdir().unwrap();
        let specs = serde_json::json!({
            "format": "computwin.specifications.v1",
            "components": [
                {
                    "id": "fx.srv.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {"p": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["t0"]}, "required": true}},
                    "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}],
                    "modes": [mode100, mode400],
                    "facts": {}
                },
                {
                    "id": "fx.cab.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {
                        "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["t0"]}, "required": true},
                        "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["t1"]}, "required": true}
                    },
                    "terminals": [
                        {"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                        {"id": "t1", "logical_index": 1, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                    ],
                    "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                    "modes": [mode100, mode400],
                    "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
                }
            ]
        });
        std::fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        std::fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.cab.v1" *) module cab(inout a, inout b); endmodule
module design;
  wire [1:0] e0, f0;
  wire s0, t0;
  srv u0(.p(e0[0])); srv u1(.p(f0[0]));
  srv u2(.p(e0[1])); srv u3(.p(f0[1]));
  srv u4(.p(s0)); srv u5(.p(t0));
  cab c0(.a(e0[0]), .b(f0[0]));
  cab c1(.a(e0[1]), .b(f0[1]));
  cab c2(.a(s0), .b(t0));
endmodule
"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_MAX_LENGTH_MM 3000 [get_nets e0]\n\
                 set_property RT_MAX_LENGTH_MM 3000 [get_nets s0]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        std::fs::write(
            &entry,
            serde_json::json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = build_stored_for_verify(&entry);
        verify_in_memory(&stored).unwrap();

        let mut bad = stored.clone();
        bad.graph
            .tamper_rows_mut("term_fact")
            .retain(|row| row[1] != crate::term_graph::Val::text(net_bindings::FACT));
        assert!(verify_in_memory(&bad).is_err());
    }

    // 2. Repeated PreferredMode (2a with exported cable) + tampers
    {
        let dir = tempfile::tempdir().unwrap();
        let specs = serde_json::json!({
            "format": "computwin.specifications.v1",
            "components": [
                {
                    "id": "fx.srv.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {"p": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["t0"]}, "required": true}},
                    "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}],
                    "modes": [mode100, mode400],
                    "facts": {}
                },
                {
                    "id": "fx.sw.v1",
                    "revision": "1",
                    "kind": "switch",
                    "switch_tier": "leaf",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {"p": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["t0", "t1"]}, "required": true}},
                    "terminals": [
                        {"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                        {"id": "t1", "logical_index": 1, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                    ],
                    "modes": [mode100, mode400],
                    "facts": {}
                },
                {
                    "id": "fx.cab.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {
                        "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["t0"]}, "required": true},
                        "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["t1"]}, "required": true}
                    },
                    "terminals": [
                        {"id": "t0", "logical_index": 0, "modes": ["eth100", "eth400"], "connector": "LcDuplex"},
                        {"id": "t1", "logical_index": 1, "modes": ["eth100", "eth400"], "connector": "LcDuplex"}
                    ],
                    "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                    "modes": [mode100, mode400],
                    "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
                }
            ]
        });
        std::fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        std::fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.sw.v1" *) module sw(inout [1:0] p); endmodule
(* blackbox, rt_spec="fx.cab.v1" *) module cab(inout a, inout b); endmodule
module sub_mod(inout ext);
  wire w_s;
  srv u(.p(w_s));
  cab c(.a(w_s), .b(ext));
endmodule
module design;
  wire [1:0] sp;
  sw top_sw(.p(sp));
  sub_mod s_b(.ext(sp[0]));
  sub_mod s_a(.ext(sp[1]));
endmodule
"#,
        )
        .unwrap();
        std::fs::write(
                dir.path().join("constraints.tcl"),
                "current_block sub_mod {\n  set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets w_s]\n}\n",
            )
            .unwrap();
        let entry = dir.path().join("design.json");
        std::fs::write(
            &entry,
            serde_json::json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = build_stored_for_verify(&entry);
        verify_in_memory(&stored).unwrap();

        // Tamper A: flip tg_cable_mode to eth100 + update preference_assessments + objective_ranks to [1, 1]
        {
            let mut bad = stored.clone();
            for row in bad.graph.tamper_rows_mut("tg_cable_mode") {
                if row[3] == crate::term_graph::Val::text("eth400") {
                    row[3] = crate::term_graph::Val::text("eth100");
                    row[4] = crate::term_graph::Val::Int(100_000_000_000);
                }
            }
            for item in bad
                .producer
                .get_mut("preference_assessments")
                .unwrap()
                .as_array_mut()
                .unwrap()
            {
                item["value"] = serde_json::json!("eth100");
                item["rank"] = serde_json::json!(1);
            }
            bad.producer.get_mut("resolution").unwrap()["candidates"][0]["objective_ranks"][0] =
                serde_json::json!([1, 1]);
            assert!(verify_in_memory(&bad).is_err());
        }

        // Tamper B: drop s_b/w_s from preference_assessments
        {
            let mut bad = stored.clone();
            let prefs = bad
                .producer
                .get_mut("preference_assessments")
                .unwrap()
                .as_array_mut()
                .unwrap();
            prefs.retain(|p| p["target"] != "s_b/w_s");
            assert!(verify_in_memory(&bad).is_err());
        }

        // Tamper C: mutate resolution mode_axis rank without changing preference_assessments
        {
            let mut bad = stored.clone();
            bad.producer.get_mut("resolution").unwrap()["candidates"][0]["objective_ranks"][0] =
                serde_json::json!([0, 1]);
            assert!(verify_in_memory(&bad).is_err());
        }
    }
}

#[test]
fn validate_cable_stock_enforces_allowed_stock_on_link_requests() {
    use fabric_verilog::constraints::{
        ClauseTarget, ConstraintObligation, ConstraintProperty as P, ConstraintValue, ObjectKind,
    };
    use fabric_verilog::specification::{BoundQuantity, Quantity, Scalar, Unit};

    let mode100: serde_json::Value = serde_json::json!({
        "id": "eth100", "protocol": "ethernet",
        "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 4}
    });
    let mk_cable = |id: &str| -> Arc<BoundSpecification> {
        let mut bound: BoundSpecification = serde_json::from_value(serde_json::json!({
                "specification": {
                    "id": id,
                    "revision": "1",
                    "kind": "cable",
                    "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                    "interfaces": {
                        "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]},"required":true},
                        "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]},"required":true}
                    },
                    "terminals": [
                        {"id": "t0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"},
                        {"id": "t1", "logical_index": 1, "modes": ["eth100"], "connector": "LcDuplex"}
                    ],
                    "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                    "modes": [mode100],
                    "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
                },
                "facts": {},
                "modes": {},
                "cable": null,
                "numa": null,
            }))
            .unwrap();
        bound.facts.insert(
            "length".into(),
            BoundQuantity {
                value: Some(2000),
                unit: Unit::Millimeters,
            },
        );
        let _ = (Quantity {
            value: Scalar::Literal { literal: 2000 },
            unit: Unit::Millimeters,
        },);
        Arc::new(bound)
    };

    let root = TermKey(0);
    let lr_term = TermKey(1);
    let mut terms = BTreeMap::new();
    terms.insert(
        root,
        Term {
            label: "design".into(),
            variant_of: None,
            reason: None,
        },
    );
    terms.insert(
        lr_term,
        Term {
            label: "lreq@#cable_stock=fx.c100.v1".into(),
            variant_of: None,
            reason: None,
        },
    );
    let mut cells = BTreeMap::new();
    cells.insert(
        root,
        vec![Cell {
            name: "lr0".into(),
            child: lr_term,
            specification: Some("fx.c100.v1".into()),
            original_module: "lreq".into(),
            source: String::new(),
        }],
    );
    cells.insert(lr_term, Vec::new());
    let placement_counts = BTreeMap::from([(root, 1), (lr_term, 1)]);
    let model = Model {
        terms,
        placements: Vec::new(),
        placement_counts,
        variant_contexts: BTreeMap::new(),
        contexts: Default::default(),
        context_overrides: Vec::new(),
        rows: BTreeMap::new(),
        cells,
        placement_overrides: Vec::new(),
        root,
        root_facts: BTreeMap::new(),
        present: BTreeSet::new(),
        orders: BTreeMap::new(),
        ranks: BTreeMap::new(),
        components_indexed: false,
    };

    let c100 = mk_cable("fx.c100.v1");
    let bound_of = |t: TermKey| -> Result<Option<Arc<BoundSpecification>>> {
        Ok((t == lr_term).then(|| Arc::clone(&c100)))
    };
    let is_lr = |_: TermKey, _: &str| Ok(true);
    let mut no_wire = |_: TermKey, _: &str| Ok(None);
    let source = ModelSource::new(&model, &model);
    let mk_clause = |allowed: &[&str]| AuthoredStockClause {
        terms: vec![root],
        property: P::AllowedCableStock,
        kind: ObjectKind::Cell,
        target: Some("lr0".into()),
        target_set: None,
        value: ConstraintValue::Alternatives(allowed.iter().map(|s| (*s).to_owned()).collect()),
        obligation: ConstraintObligation {
            target: "lr0".into(),
            kind: ObjectKind::Cell,
            property: P::AllowedCableStock,
            value: ConstraintValue::Alternatives(allowed.iter().map(|s| (*s).to_owned()).collect()),
            origins: vec![fabric_verilog::constraints::ConstraintOrigin {
                file: "constraints.tcl".into(),
                line: Some(1),
            }],
            is_default: false,
            scope: None,
        },
    };
    let _ = ClauseTarget::Name("lr0".into());

    // Matching single allowed stock succeeds even when `is_link_request` returns true.
    validate_cable_stock(
        &source,
        &model,
        &[mk_clause(&["fx.c100.v1"])],
        &[],
        &mut no_wire,
        &bound_of,
        &is_lr,
        None,
        false,
    )
    .unwrap();

    // Disallowed stock is rejected even when `is_link_request` returns true.
    let err = validate_cable_stock(
        &source,
        &model,
        &[mk_clause(&["fx.c10.v1"])],
        &[],
        &mut no_wire,
        &bound_of,
        &is_lr,
        None,
        false,
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("fx.c100.v1"), "{err:#}");
}
