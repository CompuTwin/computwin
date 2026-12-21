use super::*;
use std::collections::BTreeSet;

#[test]
fn publishing_chain_rows_transfers_their_allocations_and_order() {
    let chain = |id, base| {
        closed_row(
            TermKey(id),
            [1, 1],
            [(base, 0, 0), (0, 0, 0)],
            [0, 0],
            |i| (i as i64, 0, 0),
        )
        .into()
    };
    let cell = super::super::runs::name_row(1, "device", "cell", 1);
    let name = |id, path, base| super::super::runs::name_row(id, path, "link", base);
    let chains = Chains {
        chains: BTreeMap::from([
            (TermKey(2), vec![chain(2, 20), chain(2, 10)]),
            (TermKey(5), Vec::new()),
            (TermKey(9), vec![chain(9, 90)]),
        ]),
        names: BTreeMap::from([
            (TermKey(2), vec![name(2, "c/b", 20)]),
            (TermKey(9), vec![name(9, "c/a", 90)]),
        ]),
    };
    let chain_buffers = chains
        .chains
        .values()
        .flatten()
        .map(Vec::as_ptr)
        .collect::<Vec<_>>();
    let name_buffers = chains
        .names
        .values()
        .flatten()
        .map(Vec::as_ptr)
        .collect::<Vec<_>>();
    let mut graph = TermGraphs::default();
    graph.push("tg_name", cell.clone());
    chains.append_to(&mut graph);
    assert_eq!(
        graph.raw("tg_chain"),
        [chain(2, 20), chain(2, 10), chain(9, 90)]
    );
    assert_eq!(
        graph.raw("tg_name"),
        [cell, name(2, "c/b", 20), name(9, "c/a", 90)]
    );
    assert_eq!(
        graph
            .raw("tg_chain")
            .iter()
            .map(Vec::as_ptr)
            .collect::<Vec<_>>(),
        chain_buffers
    );
    assert_eq!(
        graph.raw("tg_name")[1..]
            .iter()
            .map(Vec::as_ptr)
            .collect::<Vec<_>>(),
        name_buffers
    );
}

#[test]
fn final_chain_emission_keeps_point_runs_across_reclaimed_geometry() {
    let term = TermKey(9);
    let mut families = ClosedFamilies::default();
    for (base, length, packed) in [
        (-7, 1, true),
        (-6, 1, true),
        (-5, 1, false),
        (-4, 1, true),
        (4, 3, true),
        (8, 1, false),
        (9, 1, true),
        (10, 1, true),
    ] {
        let column = |base, step| AffN {
            base,
            coef: vec![step],
        };
        let end = |scope| ChainEnd {
            ty: term,
            comps: vec![column(scope, 1)],
            pin: column(0, 0),
        };
        families.push(
            ClosedFamily {
                dim: vec![length],
                link: column(base * 2, 2),
                lane: column(0, 0),
                a: end(base),
                b: end(base + 20),
                hops: vec![Hop {
                    cell_path: vec![column(base + 40, 1)],
                    ty: term,
                    cable: false,
                    pin_in: Some(column(1, 0)),
                    pin_out: Some(column(2, 0)),
                }],
            },
            packed,
        );
    }
    let mut expected = Vec::new();
    emit_closed_rows(
        term,
        families.len(),
        |index| families.get(index),
        &OrderedProjection::default(),
        true,
        |row| {
            expected.push(row);
        },
    )
    .unwrap();
    assert_eq!(expected.len(), 3);
    let mut actual = Vec::new();
    emit_final_closed_rows(term, families, &OrderedProjection::default(), true, |row| {
        actual.push(row)
    })
    .unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn affine_point_blocks_preserve_first_use_and_allow_irregular_points() {
    let term = TermKey(7);
    let family = |at: u8| {
        let [low, high] = [i64::from(at & 15), i64::from(at >> 4)];
        let col = |value| konst(value, 1);
        let end = |cell, pin| ChainEnd {
            ty: term,
            comps: vec![col(cell)],
            pin: col(pin),
        };
        ClosedFamily {
            dim: vec![1],
            link: col(0),
            lane: col(0),
            a: end(low - high, low + i64::from(at == 37)),
            b: end(high * -2, low * 3),
            hops: vec![Hop {
                cell_path: vec![col(10 + high), col(low & 7)],
                ty: term,
                cable: true,
                pin_in: None,
                pin_out: None,
            }],
        }
    };
    let mut ordinary = ClosedFamilies::default();
    let mut packed = ClosedFamilies::default();
    let samples: Vec<_> = std::iter::once(0)
        .chain((0..u8::BITS).map(|bit| 1 << bit))
        .map(family)
        .collect();
    let block = packed.fixed.prepare_point_block(&samples).unwrap();
    for row in 0..=u8::MAX {
        let at = row.wrapping_mul(17);
        let strand = family(at);
        ordinary.push(strand.clone(), true);
        let stored = packed.fixed.store_point(block, at, &strand);
        assert_eq!(stored, at != 37);
        let index = if stored {
            ClosedIndex::point_block(block, at)
        } else {
            packed.insert(strand, true)
        };
        packed.order.push(index);
    }
    let (blocks, points, bytes) = packed.fixed.point_block_profile();
    assert_eq!((blocks, points), (1, 255));
    assert!(bytes < 256);
    let mut first_key = 40;
    let mut repeated_key = first_key;
    let ordinary_units = assign_closed_units(&mut ordinary, &mut first_key).unwrap();
    let packed_units = assign_closed_units(&mut packed, &mut repeated_key).unwrap();
    assert_eq!(first_key, repeated_key);
    ordinary.apply_units(ordinary_units);
    packed.apply_units(packed_units);
    for (got, expected) in packed.iter().zip(ordinary.iter()) {
        assert_eq!(got.family(), expected.family());
    }
    let mut rows = Vec::new();
    emit_final_closed_rows(term, packed, &OrderedProjection::default(), true, |row| {
        rows.push(row)
    })
    .unwrap();
    let mut expected = Vec::new();
    emit_closed_rows(
        term,
        ordinary.len(),
        |index| ordinary.get(index),
        &OrderedProjection::default(),
        true,
        |row| expected.push(row),
    )
    .unwrap();
    assert_eq!(rows, expected);
}

#[test]
fn affine_point_hop_proof_accepts_uniform_children_and_falls_back_on_a_gap() {
    let term = TermKey(0);
    let family = |at: u8| {
        let col = |value| konst(value, 1);
        let end = || ChainEnd {
            ty: TermKey(1),
            comps: vec![col(0)],
            pin: col(0),
        };
        ClosedFamily {
            dim: vec![1],
            link: col(0),
            lane: col(0),
            a: end(),
            b: end(),
            hops: vec![Hop {
                ty: TermKey(1),
                cable: true,
                cell_path: vec![col(4 - i64::from(at & 3))],
                pin_in: None,
                pin_out: None,
            }],
        }
    };
    let samples: Vec<_> = std::iter::once(0)
        .chain((0..u8::BITS).map(|bit| 1 << bit))
        .map(family)
        .collect();
    let mut storage = fixed_closed::FixedClosed::default();
    let block = storage.prepare_point_block(&samples).unwrap();
    let route = storage.get_point(block, 0);
    for (children, expected) in [
        (vec![0, 1, 1, 1, 1], true),
        (vec![0, 1, 1, 3, 1], false),
        (vec![0, 1, 1, 1], false),
    ] {
        let src = Mock {
            cells: children,
            across: Vec::new(),
        };
        let mut cx = Cx {
            src: &src,
            cells: HashMap::new(),
            across: HashMap::new(),
            pins: HashMap::new(),
        };
        assert_eq!(cx.point_block_hops_are_uniform(term, route), expected);
    }
}

#[test]
fn closed_rows_preserve_three_independent_endpoint_coordinates() {
    let term = TermKey(49);
    let column = |base, coef: [i64; 3]| AffN {
        base,
        coef: coef.to_vec(),
    };
    let family = ClosedFamily {
        dim: vec![2, 4, 4],
        link: column(0, [1, 8, 2]),
        lane: column(2, [0, 0, 0]),
        a: ChainEnd {
            ty: term,
            comps: vec![column(9, [0, 0, 1])],
            pin: column(4, [0, 1, 0]),
        },
        b: ChainEnd {
            ty: term,
            comps: vec![column(23, [1, 0, 0]), column(3, [0, 0, 1])],
            pin: column(7, [0, 1, 0]),
        },
        hops: Vec::new(),
    };
    let mut rows = Vec::new();
    closed_rows(term, &[family], false, &mut rows).unwrap();
    assert_eq!(rows.len(), 1);
    let mut lanes = super::super::runs::unpack_chain_row(&rows[0]);
    lanes.sort_by_key(|lane| match lane[0] {
        Val::Int(key) => key,
        _ => panic!("expected integer unit key"),
    });
    assert_eq!(lanes.len(), 32);
    for (key, lane) in lanes.iter().enumerate() {
        let key = key as i64;
        let site = key % 2;
        let pin = key / 8;
        let cell = key / 2 % 4;
        assert_eq!(
            lane,
            &[
                Val::Int(key),
                Val::Int(2),
                Val::text((9 + cell).to_string()),
                Val::Int(4 + pin),
                Val::text(format!("{}/{}", 23 + site, 3 + cell)),
                Val::Int(7 + pin),
            ]
        );
    }
}

#[cfg(feature = "verilog")]
#[test]
fn chain_rows_do_not_depend_on_the_rank_of_a_cable_path() {
    let term = TermKey(1);
    let col = |coef: [i64; 3]| AffN {
        base: 0,
        coef: coef.to_vec(),
    };
    let family = ClosedFamily {
        dim: vec![2, 4, 4],
        link: col([1, 2, 0]),
        lane: col([0, 0, 1]),
        a: ChainEnd {
            ty: term,
            comps: vec![col([1, 2, 0])],
            pin: col([0, 0, 1]),
        },
        b: ChainEnd {
            ty: term,
            comps: vec![col([0, 0, 1])],
            pin: col([1, 2, 0]),
        },
        hops: vec![Hop {
            cell_path: vec![col([1, 0, 0]), col([0, 1, 0])],
            ty: term,
            cable: true,
            pin_in: None,
            pin_out: None,
        }],
    };
    let mut rows = Vec::new();
    closed_rows(term, &[family], false, &mut rows).unwrap();
    assert_eq!(rows.len(), 1);
    let lanes = super::super::runs::unpack_chain_row(&rows[0]);
    assert_eq!(lanes.len(), 32);
    for (index, lane) in lanes.iter().enumerate() {
        let unit = index as i64 % 8;
        let pin = index as i64 / 8;
        assert_eq!(
            lane,
            &[
                Val::Int(unit),
                Val::Int(pin),
                Val::text(unit.to_string()),
                Val::Int(pin),
                Val::text(pin.to_string()),
                Val::Int(unit),
            ],
        );
    }
}

#[test]
fn term_production_composes_chains_once_for_graph_and_cable_modes() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/hyperscale-2gw");
    let scratch = tempfile::tempdir().unwrap();
    for file in [
        "design.v",
        "components.v",
        "constraints.tcl",
        "specifications.json",
    ] {
        std::fs::copy(source.join(file), scratch.path().join(file)).unwrap();
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({
        "HALLS": 1, "FLOORS": 1, "SPINE_HALLS": 1, "ROWS_PER_HALL": 2,
        "RACKS_PER_ROW": 2, "FLOOR_SCOPE": 0, "SPINE_FACES": 128
    });
    let manifest_file = scratch.path().join("design.json");
    std::fs::write(&manifest_file, manifest.to_string()).unwrap();
    let project = fabric_verilog::project::Project::load(&manifest_file).unwrap();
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
    let model = crate::build::term_lower(&cx).unwrap();
    let mut stored = crate::model_store::StoredModel::new(model).unwrap();
    stored.bindings = crate::build::term_build::term_bindings(&cx).unwrap();
    let projections = paths::CLOSED_FAMILY_LIST_PROJECTIONS.with(|n| n.get());
    let before = paths::CLOSED_FAMILY_PASSES.with(|n| n.get());
    let (graph, cable_paths) =
        crate::term_graph::derive::derive_build_graph(&stored, None).unwrap();
    stored.graph = graph;
    crate::term_graph::folds::add_fold_tables(&cx, &stored.model, &mut stored.graph).unwrap();
    crate::term_graph::folds::add_cable_modes_of(
        &cx,
        &mut stored,
        &cable_paths,
        None,
        Some(&project.manifest.objectives),
    )
    .unwrap();
    assert!(stored.graph.tables["tg_chain"].is_empty());
    assert!(stored.graph.row_count("tg_chain") > 0);
    assert!(!stored.graph.raw("tg_chain").is_empty());
    assert!(!stored.graph.raw("tg_cable_mode").is_empty());
    assert_eq!(paths::CLOSED_FAMILY_PASSES.with(|n| n.get()) - before, 1);
    assert_eq!(
        paths::CLOSED_FAMILY_LIST_PROJECTIONS.with(|n| n.get()),
        projections
    );
}

/// A design as a list of cells (the child type of each) and the panel tables, no model.
struct Mock {
    cells: Vec<u32>,
    across: Vec<(u32, u32)>,
}

impl ChainSource for Mock {
    fn root(&self) -> TermKey {
        TermKey(0)
    }
    fn terms_bottom_up(&self) -> Vec<TermKey> {
        vec![TermKey(1), TermKey(2), TermKey(3), TermKey(0)]
    }
    fn cells(&self, term: TermKey) -> Vec<TermKey> {
        if term == TermKey(0) {
            self.cells.iter().map(|c| TermKey(*c)).collect()
        } else {
            Vec::new()
        }
    }
    fn across(&self, term: TermKey) -> Option<Vec<(u32, u32)>> {
        (term == TermKey(2)).then(|| self.across.clone())
    }
    fn cable_pins(&self, _: TermKey) -> Option<Vec<(u32, u32)>> {
        None
    }
}

type End2 = (Vec<i64>, i64);

#[test]
fn completed_affine_routes_keep_their_exact_hops_in_packed_geometry() {
    let source = Mock {
        cells: vec![1, 1, 1, 2, 2, 1],
        across: Vec::new(),
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let family = |base, step| {
        let mut family = panel_line_family(0, 0, 0, 3, 6);
        family.hops = vec![Hop {
            cell_path: vec![AffN {
                base,
                coef: vec![step],
            }],
            ty: TermKey(1),
            cable: true,
            pin_in: Some(konst(10, 1)),
            pin_out: None,
        }];
        ClosedFamily::unassigned(family)
    };
    let carried = family(2, -1);
    let original = cx
        .split_hop_levels(TermKey(0), carried.clone().into_fam(), 0)
        .unwrap();
    assert_eq!(original.len(), 1);
    assert_eq!(
        ClosedFamily::unassigned(original.into_iter().next().unwrap()),
        carried
    );

    let mut completed = ClosedFamilies::default();
    completed.push(carried.clone(), true);
    completed.push(family(4, -2), true);
    completed.push(family(6, 0), true);
    for (ordinal, uniform) in [true, false, false].into_iter().enumerate() {
        let ClosedRoute::PackedAffine(route, _) = completed.get(ordinal) else {
            panic!("closed affine geometry should already be packed");
        };
        assert_eq!(cx.packed_hops_are_uniform(TermKey(0), route), uniform);
    }
    assert_eq!(completed.get(0).family().as_ref(), &carried);
    let mixed = completed.get(1).family().into_owned().into_fam();
    let exact = cx.split_hop_levels(TermKey(0), mixed, 0).unwrap();
    assert_eq!(exact.len(), 2);
    let hole = completed.get(2).family().into_owned().into_fam();
    let error = cx.split_hop_levels(TermKey(0), hole, 0).unwrap_err();
    assert_eq!(
        error.to_string(),
        "a hop path component names no cell of term 0"
    );
}

#[test]
fn fixed_endpoint_tags_match_the_affine_panel_and_hole_projection() {
    let source = Mock {
        cells: vec![2],
        across: vec![(6, 7), (7, 6)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let mut family = panel_line_family(0, 0, 0, 3, 6);
    family.e[1].comps = vec![konst(0, 1)];
    family.e[1].pin.coef = vec![1];
    let mut oracle = BTreeMap::new();
    for row in cx.tag(TermKey(0), family.clone(), 1).unwrap() {
        let end = &row.e[1];
        for slot in 0..row.dim[0] {
            let pin = end.pin.at(&[slot]).unwrap();
            assert_eq!(end.comps[0].at(&[slot]).unwrap(), 0);
            assert!(oracle.insert(pin, (end.leaf, end.kind)).is_none());
        }
    }
    assert_eq!(oracle.len(), 3);
    for slot in 0..3 {
        let point = family.sub(&[slot], &[1]).unwrap();
        let tagged = cx.tag(TermKey(0), point, 1).unwrap();
        assert_eq!(tagged.len(), 1);
        let end = &tagged[0].e[1];
        assert_eq!(end.pin.base, 6 + slot as i64);
        assert_eq!((end.leaf, end.kind), oracle[&end.pin.base]);
    }
    let mut invalid = family.sub(&[0], &[1]).unwrap();
    invalid.e[1].comps[0].base = 1;
    assert_eq!(
        cx.tag(TermKey(0), invalid, 1).unwrap_err().to_string(),
        "a path component names no cell of term 0"
    );
}

#[test]
fn resolve_packs_exit_runs_without_merging_different_port_names() {
    let src = Mock {
        cells: vec![],
        across: vec![],
    };
    let mut cx = Cx {
        src: &src,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let port = |name: &str, cell, pin| FEnd {
        kind: Kind::Port,
        leaf: TermKey(0),
        port: name.to_owned(),
        cell,
        comps: vec![],
        pin,
    };
    let lane = AffN {
        base: 0,
        coef: vec![1],
    };
    let input = Fam {
        dim: vec![512],
        e: [
            port("socket", Some(konst(0, 1)), lane.clone()),
            port("other", None, lane.clone()),
        ],
        hops: vec![Hop {
            ty: TermKey(3),
            cable: true,
            cell_path: vec![lane],
            pin_in: None,
            pin_out: None,
        }],
    };
    let exits: Vec<_> = (0..512)
        .map(|i| ExitRun {
            port: "socket".to_owned(),
            dim: vec![1],
            cell: konst(0, 1),
            bit: konst(i, 1),
            b: port(
                if i == 256 { "tap" } else { "bus" },
                None,
                konst(3 * i + 5, 1),
            ),
        })
        .collect();
    let before = paths::REPARAMETRIZATIONS.with(|n| n.get());
    let result = resolve(&mut cx, TermKey(0), vec![input], &exits).unwrap();
    assert_eq!(paths::REPARAMETRIZATIONS.with(|n| n.get()) - before, 0);
    assert_eq!(
        result.iter().map(|f| f.dim.as_slice()).collect::<Vec<_>>(),
        [&[256], &[1], &[255]]
    );
    let mut path = 0;
    for family in result {
        for i in 0..family.dim[0] as i64 {
            let at = |column: &AffN| column.base + column.coef[0] * i;
            assert_eq!(family.e[0].port, if path == 256 { "tap" } else { "bus" });
            assert_eq!(at(&family.e[0].pin), path * 3 + 5);
            assert_eq!(at(&family.e[1].pin), path);
            assert_eq!(at(&family.hops[0].cell_path[0]), path);
            path += 1;
        }
    }
    assert_eq!(path, 512);
}

#[test]
fn compact_resolve_stages_interleaved_points_without_changing_clauses() {
    let source = Mock {
        cells: vec![2; 64],
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let families: Vec<_> = (0..64)
        .rev()
        .map(|slot| {
            let mut input = panel_line_family(0, slot % 7, 0, 1, 1);
            input.e[1] = FEnd {
                kind: Kind::Port,
                leaf: TermKey(0),
                port: "socket".to_owned(),
                cell: Some(konst(0, 1)),
                comps: Vec::new(),
                pin: konst(slot, 1),
            };
            input
        })
        .collect();
    let lane = AffN {
        base: 0,
        coef: vec![1],
    };
    let exits = [ExitRun {
        port: "socket".to_owned(),
        dim: vec![64],
        cell: konst(0, 1),
        bit: lane.clone(),
        b: FEnd {
            kind: Kind::Dev,
            leaf: TermKey(0),
            port: String::new(),
            cell: None,
            comps: vec![lane],
            pin: konst(1, 1),
        },
    }];
    for resolve_first in [false, true] {
        let mut variants = families.clone();
        if resolve_first {
            for family in &mut variants {
                family.e.swap(0, 1);
            }
        }
        let old = resolve(&mut cx, TermKey(0), variants.clone(), &exits).unwrap();
        let exits = exit_map::ExitMap::Original(exits.to_vec());
        let new = resolve_for_panels(&mut cx, TermKey(0), variants, &exits, false).unwrap();
        assert!(new.point_count() > 0);
        assert_eq!(new.len(), old.len());
        for (actual, expected) in new.into_iter().zip(old) {
            for (actual, expected) in actual.e.iter().zip(&expected.e) {
                assert_eq!(
                    (&actual.kind, &actual.leaf, &actual.port, &actual.cell),
                    (
                        &expected.kind,
                        &expected.leaf,
                        &expected.port,
                        &expected.cell
                    )
                );
            }
            assert_eq!(
                ClosedFamily::unassigned(actual),
                ClosedFamily::unassigned(expected)
            );
        }
    }
}

#[test]
fn interleaved_exits_preserve_every_typed_lane_and_cable_position() {
    let src = Mock {
        cells: vec![],
        across: vec![],
    };
    let mut cx = Cx {
        src: &src,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let port = |name: &str, cell, pin| FEnd {
        kind: Kind::Port,
        leaf: TermKey(0),
        port: name.to_owned(),
        cell,
        comps: vec![],
        pin,
    };
    let families = (0..32)
        .map(|rack| {
            let lane = AffN {
                base: 0,
                coef: vec![1],
            };
            Fam {
                dim: vec![4],
                e: [
                    port("trunks", Some(konst(0, 1)), lane.clone()),
                    port("rack", None, konst(rack, 1)),
                ],
                hops: vec![Hop {
                    ty: TermKey(3),
                    cable: true,
                    cell_path: vec![konst(rack, 1), lane.clone()],
                    pin_in: Some(lane),
                    pin_out: None,
                }],
            }
        })
        .collect();
    let names = ["power_a", "data", "recovery", "power_b"];
    let exits: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(pin, name)| ExitRun {
            port: "trunks".to_owned(),
            dim: vec![1],
            cell: konst(0, 1),
            bit: konst(pin as i64, 1),
            b: port(name, None, konst(10 + pin as i64, 1)),
        })
        .collect();
    let result = resolve(&mut cx, TermKey(0), families, &exits).unwrap();
    assert_eq!(result.len(), 4, "one family for the 32 cables of each exit");
    let mut seen = BTreeSet::new();
    for f in result {
        assert_eq!(f.dim, [32]);
        for i in 0..32 {
            let at = |a: &AffN| a.at(&[i]).unwrap();
            let rack = at(&f.e[1].pin);
            let lane = at(f.hops[0].pin_in.as_ref().unwrap());
            assert_eq!(f.e[0].port, names[lane as usize]);
            assert_eq!(at(&f.e[0].pin), 10 + lane);
            assert_eq!(f.hops[0].ty, TermKey(3));
            assert_eq!(
                f.hops[0].cell_path.iter().map(at).collect::<Vec<_>>(),
                [rack, lane]
            );
            assert!(seen.insert((rack, lane)));
        }
    }
    let expected = (0..32)
        .flat_map(|rack| (0..4).map(move |lane| (rack, lane)))
        .collect();
    assert_eq!(seen, expected);
}

#[test]
fn natural_affine_runs_survive_crossing_physical_exit_rows() {
    let src = Mock {
        cells: vec![],
        across: vec![],
    };
    let mut cx = Cx {
        src: &src,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let port = |name: &str, cell, pin| FEnd {
        kind: Kind::Port,
        leaf: TermKey(0),
        port: name.to_owned(),
        cell,
        comps: vec![],
        pin,
    };
    let families = (0..32)
        .map(|pin| Fam {
            dim: vec![1],
            e: [
                port("trunks", Some(konst(0, 1)), konst(pin, 1)),
                port("rack", None, konst(pin, 1)),
            ],
            hops: vec![Hop {
                ty: TermKey(3),
                cable: true,
                cell_path: vec![konst(pin * 3, 1)],
                pin_in: Some(konst(pin, 1)),
                pin_out: Some(konst(99 - pin, 1)),
            }],
        })
        .collect();
    let exits: Vec<_> = (0..2)
        .map(|base| ExitRun {
            port: "trunks".to_owned(),
            dim: vec![16],
            cell: konst(0, 1),
            bit: AffN {
                base,
                coef: vec![2],
            },
            b: port(
                "panel",
                None,
                AffN {
                    base: 10 + base,
                    coef: vec![2],
                },
            ),
        })
        .collect();
    let families = resolve(&mut cx, TermKey(0), families, &exits).unwrap();
    assert_eq!(
        families.len(),
        1,
        "the consecutive 32 pins are one affine run"
    );
    let f = &families[0];
    assert_eq!(f.dim, [32]);
    assert_eq!(f.e[0].port, "panel");
    assert_eq!(f.e[1].port, "rack");
    assert_eq!(f.hops[0].ty, TermKey(3));
    for pin in 0..32 {
        let at = |aff: &AffN| aff.at(&[pin]).unwrap();
        assert_eq!(at(&f.e[0].pin), 10 + pin as i64);
        assert_eq!(at(&f.e[1].pin), pin as i64);
        assert_eq!(at(&f.hops[0].cell_path[0]), pin as i64 * 3);
        assert_eq!(at(f.hops[0].pin_in.as_ref().unwrap()), pin as i64);
        assert_eq!(at(f.hops[0].pin_out.as_ref().unwrap()), 99 - pin as i64);
    }
}

/// Every item of the closed families of the root, as unordered pairs of ends.
fn unfolded(fams: &BTreeMap<TermKey, Vec<ClosedFamily>>) -> BTreeSet<(End2, End2)> {
    let mut out = BTreeSet::new();
    for f in fams.values().flatten() {
        let total = f.uses() as usize;
        for n in 0..total {
            let mut at = vec![0u64; f.dim.len()];
            let mut rest = n as u64;
            for (x, d) in f.dim.iter().enumerate() {
                at[x] = rest % d;
                rest /= d;
            }
            let end = |e: &ChainEnd| -> End2 {
                (
                    e.comps.iter().map(|c| c.at(&at).unwrap()).collect(),
                    e.pin.at(&at).unwrap(),
                )
            };
            let (a, b) = (end(&f.a), end(&f.b));
            out.insert(if a <= b { (a, b) } else { (b, a) });
        }
    }
    out
}

#[test]
fn finished_parent_contexts_do_not_accumulate_open_families() {
    struct Parents(u32);
    impl ChainSource for Parents {
        fn root(&self) -> TermKey {
            TermKey(self.0 * 2 + 1)
        }
        fn terms_bottom_up(&self) -> Vec<TermKey> {
            (0..=self.root().0).map(TermKey).collect()
        }
        fn cells(&self, term: TermKey) -> Vec<TermKey> {
            match term.0 {
                0 => vec![],
                x if term == self.root() => (2..x).step_by(2).map(TermKey).collect(),
                x if x % 2 == 0 => vec![TermKey(x - 1)],
                _ => vec![TermKey(0)],
            }
        }
        fn across(&self, _: TermKey) -> Option<Vec<(u32, u32)>> {
            None
        }
        fn cable_pins(&self, _: TermKey) -> Option<Vec<(u32, u32)>> {
            None
        }
    }
    let src = Parents(256);
    let edges = (1..src.root().0)
        .step_by(2)
        .map(|term| {
            (
                TermKey(term),
                vec![Edge::new(
                    "cable",
                    Link::Int(0),
                    End::new("^a", 0),
                    End::new("^b", 0),
                )],
            )
        })
        .collect();
    let (closed, stats) = closed_families(&src, &edges).unwrap();
    assert!(closed.is_empty());
    assert_eq!(stats.open_kept, 256);
    assert_eq!(stats.peak_open, 1);
}

#[test]
fn panel_placements_at_different_depths_only_join_their_own_pins() {
    let panel = TermKey(2);
    let source = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let mut families = Vec::new();
    let mut expected = BTreeSet::new();
    for path in [vec![4], vec![4, 0], vec![4, 1]] {
        expected.insert(path.clone());
        let comps: Vec<_> = path.into_iter().map(|n| konst(n, 0)).collect();
        for slot in [0, 1] {
            let panel_end = FEnd {
                kind: Kind::Panel(panel),
                leaf: panel,
                port: String::new(),
                cell: None,
                comps: comps.clone(),
                pin: konst(slot, 0),
            };
            let device = FEnd {
                kind: Kind::Dev,
                leaf: TermKey(1),
                ..panel_end.clone()
            };
            families.push(Fam {
                dim: Vec::new(),
                e: [device, panel_end],
                hops: Vec::new(),
            });
        }
    }
    let joined = join_panels(&mut cx, families).unwrap();
    assert_eq!(joined.len(), expected.len());
    for f in joined {
        let [a, b] = f.e;
        assert_eq!((a.kind, b.kind), (Kind::Dev, Kind::Dev));
        assert_eq!((a.pin.base, b.pin.base), (0, 1));
        assert_eq!(a.comps, b.comps);
        assert_eq!(f.hops.len(), 1);
        assert_eq!(f.hops[0].cell_path, a.comps);
        assert!(expected.remove(&a.comps.iter().map(|c| c.base).collect::<Vec<_>>()));
    }
}

#[test]
fn point_panel_ends_join_without_allocating_affine_keys() {
    let panel = TermKey(2);
    let source = Mock {
        cells: Vec::new(),
        across: (0..16)
            .flat_map(|pin| [(pin, 31 - pin), (31 - pin, pin)])
            .collect(),
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let mut families = Vec::new();
    let mut device_paths = BTreeMap::new();
    let mut cable_paths = BTreeMap::new();
    for pin in (0..33).rev() {
        for placement in 0..246 {
            let panel_end = FEnd {
                kind: Kind::Panel(panel),
                leaf: panel,
                port: String::new(),
                cell: None,
                comps: vec![konst(5, 1), konst(placement, 1)],
                pin: AffN {
                    base: pin,
                    coef: vec![7],
                },
            };
            let device = FEnd {
                kind: Kind::Dev,
                leaf: TermKey(1),
                ..panel_end.clone()
            };
            families.push(Fam {
                dim: vec![1],
                e: [device, panel_end],
                hops: vec![Hop {
                    cell_path: vec![konst(placement, 1), konst(100 + pin, 1)],
                    ty: TermKey(3),
                    cable: true,
                    pin_in: Some(konst(1000 + pin, 1)),
                    pin_out: Some(konst(2000 + pin, 1)),
                }],
            });
            let family = families.last().unwrap();
            device_paths.insert((placement, pin), family.e[0].comps.as_ptr());
            cable_paths.insert((placement, pin), family.hops[0].cell_path.as_ptr());
        }
    }
    let before = paths::PANEL_PIN_SPLITS.with(|n| n.get());
    let joined = join_panels(&mut cx, families).unwrap();
    let closed: Vec<_> = joined.iter().filter(|f| f.e[1].kind == Kind::Dev).collect();
    let open: BTreeSet<_> = joined
        .iter()
        .filter(|f| f.e[1].kind != Kind::Dev)
        .map(|f| {
            assert_eq!(f.e[1].pin.base, 32);
            f.e[1].comps[1].base
        })
        .collect();
    assert_eq!(open, (0..246).collect());
    assert_eq!(joined.len(), 246 + 246 * 16);
    let expected: Vec<_> = (16..32)
        .rev()
        .flat_map(|pin| (0..246).map(move |placement| (placement, pin, 31 - pin)))
        .collect();
    let actual: Vec<_> = closed
        .iter()
        .map(|f| {
            let (a, b) = (&f.e[0], &f.e[1]);
            let placement = a.comps[1].base;
            assert_eq!(b.comps, a.comps);
            assert_eq!(f.hops.len(), 3);
            let panel_hop = &f.hops[1];
            assert_eq!(panel_hop.cell_path, a.comps);
            assert_eq!(panel_hop.pin_in, Some(a.pin.clone()));
            assert_eq!(panel_hop.pin_out, Some(b.pin.clone()));
            assert_eq!(f.hops[0].cell_path[1].base, 100 + a.pin.base);
            assert_eq!(f.hops[2].cell_path[1].base, 100 + b.pin.base);
            assert_eq!(f.hops[0].pin_in, Some(konst(1000 + a.pin.base, 1)));
            assert_eq!(f.hops[0].pin_out, Some(konst(2000 + a.pin.base, 1)));
            assert_eq!(f.hops[2].pin_in, Some(konst(2000 + b.pin.base, 1)));
            assert_eq!(f.hops[2].pin_out, Some(konst(1000 + b.pin.base, 1)));
            (placement, a.pin.base, b.pin.base)
        })
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(paths::PANEL_PIN_SPLITS.with(|n| n.get()) - before, 0);
    for f in closed {
        let placement = f.e[0].comps[1].base;
        for (end, hop) in [(0, 0), (1, 2)] {
            let key = (placement, f.e[end].pin.base);
            assert_eq!(f.e[end].comps.as_ptr(), device_paths[&key]);
            assert_eq!(f.hops[hop].cell_path.as_ptr(), cable_paths[&key]);
        }
    }
}

fn panel_line_family(prefix: i64, first: i64, step: i64, count: u64, pin: i64) -> Fam {
    let panel = TermKey(2);
    let panel_end = FEnd {
        kind: Kind::Panel(panel),
        leaf: panel,
        port: String::new(),
        cell: None,
        comps: vec![
            AffN {
                base: prefix,
                // A nonzero coefficient on a singleton axis is still fixed.
                coef: vec![if count == 1 { 99 } else { 0 }],
            },
            AffN {
                base: first,
                coef: vec![step],
            },
        ],
        pin: konst(pin, 1),
    };
    let device = FEnd {
        kind: Kind::Dev,
        leaf: TermKey(1),
        ..panel_end.clone()
    };
    Fam {
        dim: vec![count],
        e: [device, panel_end],
        hops: Vec::new(),
    }
}

#[test]
fn sparse_panel_slot_tuples_retain_every_coordinate_inline() {
    let left = [0, 55_999, 0, 1_200_001];
    let right = [0, 0, 17];
    let hit = PanelIntersection::new(IntersectionN::Singleton {
        left: &left,
        right: &right,
    });
    assert!(matches!(hit, PanelIntersection::PackedSlots { .. }));
    let got = (0..left.len() + right.len())
        .map(|axis| hit.slot(axis).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(got, [left.as_slice(), right.as_slice()].concat());
    assert!(std::mem::size_of::<PanelIntersection>() <= 3 * std::mem::size_of::<u64>());
    assert!(
        std::mem::size_of::<PanelPair>()
            <= std::mem::size_of::<PanelIntersection>() + 2 * std::mem::size_of::<usize>()
    );

    let too_wide = [1u64 << 35, 7];
    let hit = PanelIntersection::new(IntersectionN::Singleton {
        left: &too_wide,
        right: &[0],
    });
    assert!(matches!(hit, PanelIntersection::Slots(_)));
    assert_eq!(hit.slot(0), Some(too_wide[0]));
    assert_eq!(hit.slot(1), Some(7));
    assert_eq!(hit.slot(2), Some(0));
}

#[test]
fn matched_panel_slots_project_the_same_paths_as_affine_axes() {
    let mut left = panel_line_family(4, 12, -2, 4, 0);
    let mut right = panel_line_family(4, 1, 3, 4, 1);
    for family in [&mut left, &mut right] {
        family.hops.push(Hop {
            cell_path: vec![family.e[0].comps[1].clone()],
            ty: TermKey(7),
            cable: true,
            pin_in: Some(konst(4, 1)),
            pin_out: Some(family.e[1].pin.clone()),
        });
    }
    // These slots have the same panel coordinate 10. Reverse the
    // right route to exercise both pins and the oriented cable hop.
    let slots = PanelIntersection::Slots(vec![1, 3].into_boxed_slice());
    let (dim, axes) = slots.axes(2).unwrap();
    let original = connect_panel_match((&left, 1), (&right, 1), &dim, &axes).unwrap();
    let borrowed = connect_panel_slots(
        (SlotRoute::Family(Cow::Borrowed(&left)), 1),
        (SlotRoute::Family(Cow::Borrowed(&right)), 1),
        &slots,
    )
    .unwrap();
    assert_eq!(format!("{borrowed:?}"), format!("{original:?}"));
    assert_eq!(borrowed.hops.len(), 3);
    assert_eq!(borrowed.hops[1].cell_path[1].base, 10);
    assert_eq!(borrowed.hops[2].pin_in.as_ref().unwrap().base, 1);
    assert_eq!(borrowed.hops[2].pin_out.as_ref().unwrap().base, 4);

    let left_point = left.sub(&[1], &[1]).unwrap();
    let right_point = right.sub(&[3], &[1]).unwrap();
    for (a, b, indices) in [
        (&left_point, &right, [0, 3]),
        (&left, &right_point, [1, 0]),
        (&left_point, &right_point, [0, 0]),
        (&left_point, &right_point, [1, 1]),
    ] {
        let mut routes = OrderedRoutes::default();
        routes.push(a.clone());
        routes.push(b.clone());
        let slots = PanelIntersection::Slots(indices.to_vec().into_boxed_slice());
        let (dim, axes) = slots.axes(2).unwrap();
        let expected = connect_panel_match((a, 1), (b, 1), &dim, &axes).unwrap();
        let output = connect_panel_slots(
            (SlotRoute::new(routes.get(0).unwrap(), None), 1),
            (SlotRoute::new(routes.get(1).unwrap(), None), 1),
            &slots,
        )
        .unwrap();
        assert_eq!(format!("{output:?}"), format!("{expected:?}"));
    }
}

#[test]
fn dense_alternating_panel_points_keep_original_matches_across_a_sparse_exception() {
    const SIZE: i64 = 4096;
    let source = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let mut inputs = Vec::new();
    for index in 0..SIZE {
        let slot = index * 17 % SIZE;
        let mut point = panel_line_family(8, slot, 0, 1, 1);
        point.e[0].pin = konst(-30 + slot % 2 + 3 * i64::from(slot == 37), 1);
        point.hops.push(Hop {
            cell_path: vec![konst(slot / 8, 1)],
            ty: TermKey(7),
            cable: true,
            pin_in: Some(konst(4, 1)),
            pin_out: Some(konst(5, 1)),
        });
        inputs.push(point);
    }
    let mut anchor = panel_line_family(8, 0, 1, SIZE as u64, 0);
    anchor.hops.push(Hop {
        cell_path: vec![
            konst(4, 1),
            AffN {
                base: 0,
                coef: vec![1],
            },
        ],
        ty: TermKey(7),
        cable: true,
        pin_in: Some(konst(1, 1)),
        pin_out: Some(konst(3, 1)),
    });
    inputs.push(anchor);
    let expected = join_panels(&mut cx, inputs.clone()).unwrap();
    let mut compact = OrderedRoutes::default();
    for family in inputs {
        compact.push(family);
    }
    let used = || paths::PANEL_DIRECT_CLOSED_POINTS.with(|count| count.get());
    let before = used();
    let (actual, rest) = join_panel_families(&mut cx, compact, true, false).unwrap();
    assert!(rest.is_empty());
    assert_eq!(actual.len(), expected.len());
    assert_eq!(used() - before, 15 * (fixed_closed::POINT_BLOCK_LENGTH - 7));
    for (got, want) in actual.iter().zip(expected) {
        assert_eq!(*got.family(), ClosedFamily::unassigned(want));
    }
}

#[test]
fn cable_units_agree_on_a_partial_affine_overlap() {
    let routes = [(0, 0), (9, 2)].map(|(carrier, shared_start)| {
        let mut family = panel_line_family(0, shared_start, 1, 4, 0);
        family.e[1].kind = Kind::Dev;
        family.hops = [(TermKey(2), carrier, 0), (TermKey(5), 5, shared_start)]
            .into_iter()
            .map(|(ty, prefix, base)| Hop {
                cell_path: vec![
                    konst(prefix, 1),
                    AffN {
                        base,
                        coef: vec![1],
                    },
                ],
                ty,
                cable: true,
                pin_in: None,
                pin_out: None,
            })
            .collect();
        family
    });
    let (routes, units) = assign_units(routes.into(), &mut 0).unwrap();
    assert_eq!(routes.len(), 4);
    let mut by_cable = BTreeMap::<i64, Vec<i64>>::new();
    for (family, (key, _)) in routes.iter().zip(units) {
        for slot in 0..family.dim[0] {
            let cell = family.hops[1].cell_path[1].at(&[slot]).unwrap();
            by_cable
                .entry(cell)
                .or_default()
                .push(key.at(&[slot]).unwrap());
        }
    }
    assert_eq!(
        by_cable.values().map(Vec::len).collect::<Vec<_>>(),
        [1, 1, 2, 2, 1, 1]
    );
    assert!(by_cable
        .values()
        .all(|ids| ids.iter().all(|id| *id == ids[0])));
    assert_eq!(
        by_cable
            .values()
            .map(|ids| ids[0])
            .collect::<BTreeSet<_>>()
            .len(),
        6
    );
}

#[test]
fn unit_contact_batches_reuse_a_bounded_worker_set_in_order() {
    let groups = [[0u32], [1], [2], [3], [4], [5], [6], [7], [8], [9], [10]];
    let groups: Vec<_> = groups.iter().map(|group| group.as_slice()).collect();
    let answer = |group| match group {
        5 => Err("first cut error"),
        6 => Err("second cut error"),
        _ => Ok(group),
    };
    let solve = |group: &[u32]| (std::thread::current().id(), answer(group[0]));
    for (threads, width) in [(1, 4), (2, 4), (3, 4), (4, 4), (16, 1), (16, 4)] {
        let ambient = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let ambient_ids: std::collections::HashSet<_> = ambient
            .broadcast(|_| std::thread::current().id())
            .into_iter()
            .collect();
        let results = ambient.install(|| {
            with_unit_contact_workers(width, || {
                groups
                    .chunks(width)
                    .flat_map(|batch| match batch {
                        [group] => vec![solve(group)],
                        _ => solve_unit_batch(batch, &solve),
                    })
                    .collect::<Vec<_>>()
            })
        });
        let actual: Vec<_> = results.iter().map(|&(_, result)| result).collect();
        assert_eq!(
            actual,
            groups
                .iter()
                .map(|group| answer(group[0]))
                .collect::<Vec<_>>()
        );
        let workers: std::collections::HashSet<_> =
            results.iter().map(|&(worker, _)| worker).collect();
        if width > 1 && threads > width {
            assert!(
                workers.is_disjoint(&ambient_ids),
                "wide contact waves used ambient workers"
            );
        } else {
            assert!(
                workers.is_subset(&ambient_ids),
                "narrow contact waves started new workers"
            );
        }
        assert!(workers.len() <= threads.min(width));
        let ordered: std::result::Result<Vec<_>, _> = actual.into_iter().collect();
        assert_eq!(ordered, Err("first cut error"));
    }
}

#[test]
fn unit_refinement_reuses_only_disjoint_unaffected_components() {
    let route = |component, carrier, shared| {
        let mut family = panel_line_family(component, shared, 1, 4, 0);
        family.e[1].kind = Kind::Dev;
        family.hops = [(TermKey(2), 0, carrier), (TermKey(5), 1, shared)]
            .into_iter()
            .map(|(ty, leg, position)| Hop {
                cell_path: vec![
                    konst(component, 1),
                    konst(leg, 1),
                    AffN {
                        base: position,
                        coef: vec![1],
                    },
                ],
                ty,
                cable: true,
                pin_in: None,
                pin_out: None,
            })
            .collect();
        family
    };
    let mut inputs = Vec::new();
    for component in 0..96 {
        inputs.push(route(component, 0, 0));
        inputs.push(route(component, 9, if component == 49 { 2 } else { 0 }));
    }
    // Interleave components so selected family ordinals do not happen to
    // be adjacent and the earlier unaffected keys are still the owner roots.
    inputs.rotate_left(53);
    let count = inputs.len();
    let assigned = |reuse, partition| {
        let mut families = ClosedFamilies::default();
        for route in inputs.iter().cloned() {
            families.push(ClosedFamily::unassigned(route), true);
        }
        let order_capacity = families.order.capacity();
        let before = paths::UNIT_JOIN_FAMILIES.with(|counter| counter.get());
        paths::UNIT_JOIN_PEAK_FAMILIES.with(|peak| peak.set(0));
        let mut next = 37;
        let units =
            assign_closed_units_with_strategy(&mut families, &mut next, reuse, partition).unwrap();
        assert_eq!(
            families.order.capacity(),
            order_capacity.max(families.len())
        );
        let peak = paths::UNIT_JOIN_PEAK_FAMILIES.with(|counter| counter.get());
        let work = paths::UNIT_JOIN_FAMILIES.with(|counter| counter.get()) - before;
        let payload = families
            .iter()
            .map(|route| route.family().into_owned())
            .collect::<Vec<_>>();
        (payload, units, next, work, peak)
    };
    let (old_rows, old_units, old_next, old_work, old_peak) = assigned(false, false);
    let (new_rows, new_units, new_next, new_work, _) = assigned(true, false);
    let (partitioned_rows, partitioned_units, partitioned_next, partitioned_work, partitioned_peak) =
        assigned(true, true);
    assert_eq!(old_rows.len(), count + 2);
    assert_eq!(new_rows, old_rows);
    assert_eq!(new_units, old_units);
    assert_eq!(new_next, old_next);
    assert_eq!(old_work, 2 * count + 2);
    assert_eq!(new_work, count + 4);
    assert_eq!(partitioned_rows, old_rows);
    assert_eq!(partitioned_units, old_units);
    assert_eq!(partitioned_next, old_next);
    assert_eq!(partitioned_work, new_work);
    assert_eq!(old_peak, count + 2);
    assert_eq!(partitioned_peak, 4);
}

#[test]
fn unit_refinement_reports_the_first_cut_in_family_order() {
    let mut overflowing = panel_line_family(0, 0, 1, 2, 0);
    overflowing.e[0].pin = AffN {
        base: i64::MAX,
        coef: vec![1],
    };
    let mut wrong_rank = overflowing.clone();
    wrong_rank.e[0].pin.coef.clear();
    for (routes, expected) in [
        (
            [overflowing.clone(), wrong_rank.clone()],
            AffineError::Overflow,
        ),
        ([wrong_rank, overflowing], AffineError::Shape),
    ] {
        let mut families = ClosedFamilies::default();
        for route in routes {
            families.push(ClosedFamily::unassigned(route), false);
        }
        let cuts = BTreeMap::from([
            (0, BTreeMap::from([(0, BTreeSet::from([1]))])),
            (1, BTreeMap::from([(0, BTreeSet::from([1]))])),
        ]);
        let err = refine_closed_order(&mut families, cuts, None).unwrap_err();
        assert_eq!(
            err.to_string(),
            af::<()>(Err(expected)).unwrap_err().to_string()
        );
    }
}

#[test]
fn fixed_units_keep_only_bases_in_the_assignment_table() {
    let mut families = ClosedFamilies::default();
    for (start, step, count) in [(10, 0, 1), (20, -1, 1), (30, 1, 2)] {
        let mut family = panel_line_family(0, start, 0, count, 0);
        family.e[1].kind = Kind::Dev;
        family.hops.push(Hop {
            ty: TermKey(3),
            cable: true,
            cell_path: vec![AffN {
                base: start,
                coef: vec![step],
            }],
            pin_in: None,
            pin_out: None,
        });
        families.push(ClosedFamily::unassigned(family), true);
    }
    let units = assign_closed_units(&mut families, &mut 7).unwrap();
    assert!(std::mem::size_of_val(&units[0]) <= 24);
    assert!(units[0].coefficients.is_none());
    assert!(units[1..].iter().all(|unit| unit.coefficients.is_some()));
    families.apply_units(units);
    for (route, (base, step)) in families.iter().zip([(7, 0), (17, -1), (27, 1)]) {
        let route = route.family();
        assert_eq!(
            route.link,
            AffN {
                base,
                coef: vec![step]
            }
        );
        assert_eq!(route.lane, konst(0, 1));
    }
}

#[test]
fn shared_fixed_cable_assigns_one_unit_without_pair_solves() {
    let families: Vec<_> = (0..64)
        .map(|cell| {
            let mut family = panel_line_family(0, cell, 0, 1, 0);
            family.e[1].kind = Kind::Dev;
            family.hops = [(TermKey(2), cell), (TermKey(5), 64)]
                .into_iter()
                .map(|(ty, path)| Hop {
                    cell_path: vec![konst(path, 1)],
                    ty,
                    cable: true,
                    pin_in: None,
                    pin_out: None,
                })
                .collect();
            family
        })
        .collect();
    let before = fabric_model::affine::run_pair_tests();
    let (families, units) = assign_units(families, &mut 0).unwrap();
    assert_eq!(families.len(), 64);
    assert!(units.iter().all(|(key, _)| key.base == 0));
    assert_eq!(fabric_model::affine::run_pair_tests() - before, 0);
}

#[test]
fn shared_fixed_cable_uses_one_match_when_a_range_overlaps_it() {
    let route = |first, count, carrier, carrier_cell, cable_cell| {
        let mut family = panel_line_family(0, first, 1, count, 0);
        family.e[1].kind = Kind::Dev;
        family.hops = [
            (TermKey(2), carrier, carrier_cell),
            (TermKey(5), 5, cable_cell),
        ]
        .into_iter()
        .map(|(ty, prefix, base)| Hop {
            cell_path: vec![
                konst(prefix, 1),
                AffN {
                    base,
                    coef: vec![1],
                },
            ],
            ty,
            cable: true,
            pin_in: None,
            pin_out: None,
        })
        .collect();
        family
    };
    let mut families: Vec<_> = (0..64).map(|cell| route(cell, 1, 0, cell, 2)).collect();
    families.push(route(0, 4, 3, 0, 0));
    let before = fabric_model::affine::run_pair_tests();
    let (hits_before, records_before) = paths::UNIT_MATCH_PROJECTIONS.with(|n| n.get());
    let (families, units) = assign_units(families, &mut 0).unwrap();
    let mut by_cable = BTreeMap::<i64, Vec<i64>>::new();
    for (family, (key, _)) in families.iter().zip(units) {
        for slot in 0..family.dim[0] {
            let cell = family.hops[1].cell_path[1].at(&[slot]).unwrap();
            by_cable
                .entry(cell)
                .or_default()
                .push(key.at(&[slot]).unwrap());
        }
    }
    assert_eq!(
        by_cable.values().map(Vec::len).collect::<Vec<_>>(),
        [1, 1, 65, 1]
    );
    assert!(by_cable
        .values()
        .all(|keys| keys.iter().all(|key| *key == keys[0])));
    assert_eq!(
        by_cable
            .values()
            .map(|keys| keys[0])
            .collect::<BTreeSet<_>>()
            .len(),
        4
    );
    let examined = fabric_model::affine::run_pair_tests() - before;
    eprintln!("mixed fixed cable candidate matches: {examined}");
    assert!(examined <= 73, "{examined} candidate cable matches");
    let (hits, records) = paths::UNIT_MATCH_PROJECTIONS.with(|n| n.get());
    assert!(hits > hits_before, "exercise an affine match");
    assert_eq!(
        records - records_before,
        hits - hits_before,
        "retain one coordinate record per usable match"
    );
}

#[test]
fn repeated_cable_hops_solve_the_first_usable_match_only() {
    let family = |offset| {
        let mut family = panel_line_family(0, offset, 1, 4, 0);
        family.e[1].kind = Kind::Dev;
        family.hops = (0..16)
            .map(|position| Hop {
                cell_path: vec![
                    konst(position, 1),
                    AffN {
                        base: 0,
                        coef: vec![1],
                    },
                ],
                ty: TermKey(1),
                cable: true,
                pin_in: None,
                pin_out: None,
            })
            .collect();
        family
    };
    let before = fabric_model::affine::run_pair_tests();
    let (families, units) = assign_units(vec![family(0), family(4)], &mut 0).unwrap();
    assert_eq!(families.len(), 2);
    assert_eq!(units[0].0, units[1].0);
    assert_eq!(
        (0..4)
            .map(|slot| units[0].0.at(&[slot]).unwrap())
            .collect::<Vec<_>>(),
        [0, 1, 2, 3],
    );
    assert_eq!(fabric_model::affine::run_pair_tests() - before, 1);
}

#[test]
fn closed_routes_stay_in_order_without_reentering_panel_matching() {
    let source = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let mut inputs = Vec::new();
    for prefix in [11, 9, 8, 10] {
        let mut family = panel_line_family(prefix, 0, 0, 1, 0);
        if prefix >= 10 {
            family.e[1].kind = Kind::Dev;
        }
        inputs.push(family);
    }
    inputs.extend([9, 8].map(|prefix| panel_line_family(prefix, 0, 0, 1, 1)));

    let before = paths::CLOSED_PANEL_SCANS.with(std::cell::Cell::get);
    let joined = join_panels(&mut cx, inputs).unwrap();
    assert_eq!(
        joined
            .iter()
            .map(|family| family.e[0].comps[0].base)
            .collect::<Vec<_>>(),
        [11, 10, 9, 8]
    );
    assert_eq!(
        paths::CLOSED_PANEL_SCANS.with(std::cell::Cell::get) - before,
        0
    );
}

#[test]
fn interleaved_fixed_matches_pack_by_panel_family() {
    let source = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let mut inputs = Vec::new();
    for slot in 0..16 {
        for (prefix, position) in [(8, slot + 16), (9, slot), (8, slot), (9, slot + 16)] {
            inputs.push(panel_line_family(prefix, position, 0, 1, 0));
        }
    }
    for prefix in [8, 9] {
        inputs.push(panel_line_family(prefix, 0, 1, 32, 1));
    }
    let packed = join_panels(&mut cx, inputs.clone()).unwrap();
    let mut compact = OrderedRoutes::default();
    for family in inputs {
        compact.push(family);
    }
    assert_eq!(compact.point_count(), 64);
    let (compact, unresolved) = join_panel_families(&mut cx, compact, false, false).unwrap();
    assert!(unresolved.is_empty());
    assert_eq!(
        compact
            .iter()
            .map(|route| route.family().into_owned())
            .collect::<Vec<_>>(),
        packed
            .iter()
            .cloned()
            .map(ClosedFamily::unassigned)
            .collect::<Vec<_>>()
    );
    assert_eq!(packed.len(), 2);
    assert_eq!(packed[0].e[0].comps[0].base, 8);
    assert_eq!(packed[1].e[0].comps[0].base, 9);
    let mut paths = BTreeSet::new();
    for family in packed {
        assert_eq!(family.dim, [32]);
        assert!(family.e.iter().all(|end| end.kind == Kind::Dev));
        let [panel] = family.hops.as_slice() else {
            panic!("expected one panel")
        };
        for slot in 0..32 {
            let pair = |columns: &[AffN]| {
                (
                    columns[0].at(&[slot]).unwrap(),
                    columns[1].at(&[slot]).unwrap(),
                )
            };
            let path = pair(&panel.cell_path);
            assert_eq!(pair(&family.e[0].comps), path);
            assert_eq!(pair(&family.e[1].comps), path);
            assert_eq!(panel.pin_in.as_ref().unwrap().at(&[slot]).unwrap(), 0);
            assert_eq!(panel.pin_out.as_ref().unwrap().at(&[slot]).unwrap(), 1);
            assert!(paths.insert(path));
        }
    }
    assert_eq!(
        paths,
        [8, 9]
            .into_iter()
            .flat_map(|prefix| (0..32).map(move |slot| (prefix, slot)))
            .collect()
    );
}

#[test]
fn panel_slot_claims_preserve_order_and_keep_distant_slots_sparse() {
    let expected = (0..4096u128)
        .filter(|n| n % 3 != 0)
        .chain([1 << 100, u128::MAX])
        .collect::<BTreeSet<_>>();
    let claimed = expected
        .iter()
        .rev()
        .chain(&expected)
        .copied()
        .collect::<ClaimedPanelSlots>();
    assert_eq!(claimed.len, expected.len());
    assert_eq!(claimed.words.len(), 34);
    assert!(claimed.iter().eq(expected.iter().copied()));
    for slot in (0..4096).chain([1 << 99, 1 << 100, u128::MAX - 1, u128::MAX]) {
        assert_eq!(claimed.contains(slot), expected.contains(&slot));
    }
}

#[test]
fn alternating_claimed_panel_slots_leave_one_affine_box() {
    let mut family = panel_line_family(8, 0, 1, 128, 0);
    family.dim.push(8);
    for end in &mut family.e {
        for column in end.comps.iter_mut().chain(std::iter::once(&mut end.pin)) {
            column.coef.push(0);
        }
        end.comps.push(AffN {
            base: 0,
            coef: vec![0, 1],
        });
    }
    let claimed = (0..8)
        .flat_map(|row| (0..128).step_by(2).map(move |x| x + 128 * row))
        .collect();
    let mut remaining = Vec::new();
    remaining_panel_box(&family, &claimed, &mut remaining).unwrap();
    let [remainder] = remaining.as_slice() else {
        panic!("expected one affine complement, got {}", remaining.len());
    };
    assert_eq!(remainder.dim, [64, 8]);
    for row in 0..8 {
        for slot in 0..64 {
            let indices = [slot, row];
            for end in &remainder.e {
                assert_eq!(end.comps[0].at(&indices).unwrap(), 8);
                assert_eq!(end.comps[1].at(&indices).unwrap(), 2 * slot as i64 + 1);
                assert_eq!(end.comps[2].at(&indices).unwrap(), row as i64);
                assert_eq!(end.pin.at(&indices).unwrap(), 0);
            }
        }
    }
}

#[test]
fn fixed_hop_paths_keep_their_storage_through_type_validation() {
    let source = Mock {
        cells: vec![1, 2, 2],
        across: vec![],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let mut family = panel_line_family(0, 0, 0, 1, 0);
    family.hops.push(Hop {
        cell_path: vec![AffN {
            base: 1,
            coef: vec![9],
        }],
        ty: TermKey(2),
        cable: true,
        pin_in: Some(konst(3, 1)),
        pin_out: Some(konst(4, 1)),
    });
    let path_storage = family.hops[0].cell_path.as_ptr();
    let [mut checked]: [Fam; 1] = cx
        .split_hop_levels(TermKey(0), family, 0)
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(checked.hops[0].cell_path.as_ptr(), path_storage);
    assert_eq!(checked.hops[0].cell_path[0].at(&[0]).unwrap(), 1);
    assert_eq!(
        checked.hops[0].pin_out.as_ref().unwrap().at(&[0]).unwrap(),
        4
    );
    checked.hops[0].cell_path[0].base = 3;
    let error = cx.split_hop_levels(TermKey(0), checked, 0).unwrap_err();
    assert_eq!(
        error.to_string(),
        "a hop path component names no cell of term 0"
    );
}

#[test]
fn disjoint_panel_sockets_consume_only_their_own_slots() {
    let source = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let family = panel_line_family;
    let splits = || paths::PANEL_PIN_SPLITS.with(|n| n.get());
    // Each socket terminates at a different position in the same panel family.
    let mut sockets = vec![family(8, 0, 1, 32, 0)];
    sockets.extend((0..32).rev().map(|slot| family(8, slot, 0, 1, 1)));
    let before = splits();
    let routes = join_panels(&mut cx, sockets).unwrap();
    let socket_splits = splits() - before;
    let [route] = routes.as_slice() else {
        panic!(
            "expected one packed run of all 32 closed strands, got {}",
            routes.len()
        );
    };
    assert_eq!(route.dim, [32]);
    assert!(route.e.iter().all(|end| end.kind == Kind::Dev));
    let mut routed = BTreeSet::new();
    for i in 0..32 {
        let at = [i];
        let position = route.e[0].comps[1].at(&at).unwrap();
        assert_eq!(position, route.e[1].comps[1].at(&at).unwrap());
        assert!(routed.insert(position));
    }
    assert_eq!(routed, (0..32).collect());
    assert_eq!(
        socket_splits, 1,
        "only the varying line needs a panel pin split"
    );
    // The same sockets can leave open strands at a second panel.
    let mut trunk = vec![family(8, 0, 1, 32, 0)];
    trunk.extend((0..32).rev().map(|slot| {
        let mut continuation = family(8, slot, 0, 1, 1);
        continuation.e[0].kind = Kind::Panel(TermKey(2));
        continuation.e[0].leaf = TermKey(2);
        continuation.e[0].comps[0].base = 12;
        continuation
    }));
    let before = splits();
    let routes = join_panels(&mut cx, trunk).unwrap();
    let continuation_splits = splits() - before;
    let [route] = routes.as_slice() else {
        panic!("expected one packed run of all 32 open strands");
    };
    assert_eq!(route.dim, [32]);
    assert_eq!(route.e[0].kind, Kind::Dev);
    assert_eq!(route.e[1].kind, Kind::Panel(TermKey(2)));
    let mut connected = BTreeSet::new();
    for i in 0..32 {
        let at = [i];
        assert_eq!(route.e[1].comps[0].at(&at).unwrap(), 12);
        let position = route.e[0].comps[1].at(&at).unwrap();
        assert_eq!(position, route.e[1].comps[1].at(&at).unwrap());
        assert!(connected.insert(position));
    }
    assert_eq!(connected, (0..32).collect());
    assert!(
            continuation_splits <= 65,
            "32 disjoint sockets should share one pass even when paths continue, saw {continuation_splits} pin splits"
        );
    // The second point at slot 2 cannot consume it again. Slots 1 and 3
    // on the line must survive, including the hole between claimed slots.
    let holes = join_panels(
        &mut cx,
        vec![
            family(9, 0, 1, 5, 0),
            family(9, 4, 0, 1, 1),
            family(9, 2, 0, 1, 1),
            family(9, 2, 0, 1, 1),
            family(9, 0, 0, 1, 1),
        ],
    )
    .unwrap();
    let mut surplus = Vec::new();
    let mut connected = Vec::new();
    for r in holes {
        assert_eq!(r.dim.len(), 1);
        let open_end = r.e.iter().find(|end| matches!(end.kind, Kind::Panel(_)));
        for i in 0..r.dim[0] {
            let at = [i];
            let slot = r.e[0].comps[1].at(&at).unwrap();
            if let Some(end) = open_end {
                surplus.push((slot, end.pin.at(&at).unwrap()));
            } else {
                assert_eq!(slot, r.e[1].comps[1].at(&at).unwrap());
                connected.push(slot);
            }
        }
    }
    surplus.sort_unstable();
    connected.sort_unstable();
    assert_eq!(surplus, [(1, 0), (2, 1), (3, 0)]);
    assert_eq!(connected, [0, 2, 4]);
}

#[test]
fn independent_fixed_matches_can_consume_a_two_axis_panel_family() {
    let source = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let mut batch = panel_line_family(8, 0, 1, 8, 0);
    batch.dim.push(16);
    for end in &mut batch.e {
        for col in end.comps.iter_mut().chain(std::iter::once(&mut end.pin)) {
            col.coef.push(0);
        }
        end.comps.push(AffN {
            base: 0,
            coef: vec![0, 1],
        });
    }
    let claimed = BTreeSet::from([0, 9, 35, 127]);
    let mut rest = Vec::new();
    remaining_panel_box(&batch, &claimed.iter().copied().collect(), &mut rest).unwrap();
    assert_eq!(rest.iter().map(|f| f.dim[0] * f.dim[1]).sum::<u64>(), 124);
    let mut remaining = BTreeSet::new();
    for family in rest {
        let end = &family.e[0];
        for i in 0..family.dim[0] {
            for j in 0..family.dim[1] {
                let x = end.comps[1].at(&[i, j]).unwrap() as u128;
                let y = end.comps[2].at(&[i, j]).unwrap() as u128;
                assert!(remaining.insert(x + 8 * y));
            }
        }
    }
    assert_eq!(
        remaining,
        (0..128).filter(|n| !claimed.contains(n)).collect()
    );

    let mut families = vec![batch];
    for x in 0..8 {
        for y in 0..16 {
            let mut socket = panel_line_family(8, x, 0, 1, 1);
            for end in &mut socket.e {
                end.comps.push(konst(y, 1));
            }
            families.push(socket);
        }
    }
    let splits = || paths::PANEL_PIN_SPLITS.with(|n| n.get());
    let before = splits();
    let routes = join_panels(&mut cx, families).unwrap();
    let mut found = BTreeSet::new();
    for route in routes {
        assert_eq!(route.dim.len(), 1);
        assert!(route.e.iter().all(|end| end.kind == Kind::Dev));
        for i in 0..route.dim[0] {
            let coordinate = |end: &FEnd| {
                (
                    end.comps[1].at(&[i]).unwrap(),
                    end.comps[2].at(&[i]).unwrap(),
                )
            };
            assert_eq!(coordinate(&route.e[0]), coordinate(&route.e[1]));
            assert!(found.insert(coordinate(&route.e[0])));
        }
    }
    let want = (0..8).flat_map(|x| (0..16).map(move |y| (x, y))).collect();
    assert_eq!(found, want);
    assert_eq!(
        splits() - before,
        1,
        "the entire two-axis family should join in one pass"
    );
}

#[test]
fn independent_fixed_panel_matches_share_both_family_boxes() {
    let source = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let mut across = panel_line_family(8, 0, 1, 16, 0);
    for end in &mut across.e {
        end.comps.push(konst(0, 1));
    }
    let mut families = vec![across];
    for x in 0..16 {
        let mut down = panel_line_family(8, x, 0, 2, 1);
        for end in &mut down.e {
            end.comps.push(AffN {
                base: 0,
                coef: vec![1],
            });
        }
        families.push(down);
    }
    let splits = || paths::PANEL_PIN_SPLITS.with(|n| n.get());
    let before = splits();
    let routes = join_panels(&mut cx, families).unwrap();
    let mut joined = Vec::new();
    let mut open = Vec::new();
    for route in routes {
        assert_eq!(route.dim.len(), 1);
        let [first, last] = &route.e;
        assert_eq!(first.kind, Kind::Dev);
        for i in 0..route.dim[0] {
            let xy = |end: &FEnd| {
                (
                    end.comps[1].at(&[i]).unwrap(),
                    end.comps[2].at(&[i]).unwrap(),
                )
            };
            if last.kind == Kind::Dev {
                assert_eq!(xy(first), xy(last));
                joined.push(xy(first));
            } else {
                assert!(matches!(last.kind, Kind::Panel(_)));
                open.push(xy(last));
            }
        }
    }
    joined.sort_unstable();
    open.sort_unstable();
    assert_eq!(joined, (0..16).map(|x| (x, 0)).collect::<Vec<_>>());
    assert_eq!(open, (0..16).map(|x| (x, 1)).collect::<Vec<_>>());
    assert_eq!(splits() - before, 17, "each varying pin is split once");
}

#[test]
fn equally_spaced_paths_stay_packed_between_panels() {
    let source = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let mut families = vec![panel_line_family(8, 0, 1, 64, 0)];
    for x in 0..64 {
        let mut through = panel_line_family(8, x, 0, 1, 1);
        through.e[0].kind = Kind::Panel(TermKey(2));
        through.e[0].leaf = TermKey(2);
        through.e[0].comps[0].base = 9;
        through.e[0].pin.base = 0;
        families.push(through);
    }
    let routes = join_panels(&mut cx, families).unwrap();
    let [route] = routes.as_slice() else {
        panic!("expected one affine family, got {}", routes.len());
    };
    assert_eq!(route.dim, [64]);
    assert_eq!(route.e[0].kind, Kind::Dev);
    assert_eq!(route.e[1].kind, Kind::Panel(TermKey(2)));
    let [hop] = route.hops.as_slice() else {
        panic!("missing joined panel hop")
    };
    for x in 0..64 {
        let at = [x];
        assert_eq!(route.e[0].comps[0].at(&at).unwrap(), 8);
        assert_eq!(route.e[1].comps[0].at(&at).unwrap(), 9);
        assert_eq!(hop.cell_path[0].at(&at).unwrap(), 8);
        for col in [
            &route.e[0].comps[1],
            &route.e[1].comps[1],
            &hop.cell_path[1],
        ] {
            assert_eq!(col.at(&at).unwrap(), x as i64);
        }
        assert_eq!(hop.pin_in.as_ref().unwrap().at(&at).unwrap(), 0);
        assert_eq!(hop.pin_out.as_ref().unwrap().at(&at).unwrap(), 1);
    }
}

#[test]
fn panel_rounds_leave_unchanged_disjoint_ends_alone() {
    let source = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let mut families: Vec<_> = (0..128)
        .map(|placement| panel_line_family(placement, 0, 1, 2, 0))
        .collect();
    families.push(panel_line_family(200, 0, 0, 1, 1));
    let mut middle = panel_line_family(200, 0, 0, 1, 0);
    middle.e[0] = panel_line_family(201, 0, 0, 1, 0).e[1].clone();
    families.push(middle);
    families.push(panel_line_family(201, 0, 0, 1, 1));

    let splits = || paths::PANEL_PIN_SPLITS.with(|n| n.get());
    let before = splits();
    let routes = join_panels(&mut cx, families).unwrap();
    assert_eq!(routes.len(), 129);
    let closed: Vec<_> = routes
        .iter()
        .filter(|r| r.e.iter().all(|e| e.kind == Kind::Dev))
        .collect();
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].e[0].comps[0].base, 201);
    assert_eq!(closed[0].e[1].comps[0].base, 200);
    assert_eq!(closed[0].hops.len(), 2);
    assert_eq!(
        splits() - before,
        128,
        "each disjoint line needs one split total"
    );
}

#[test]
fn later_panel_rounds_reuse_a_bounded_worker_pool() {
    let ambient = rayon::ThreadPoolBuilder::new()
        .num_threads(16)
        .build()
        .unwrap();
    let ids = || {
        rayon::broadcast(|_| std::thread::current().id())
            .into_iter()
            .collect::<std::collections::HashSet<_>>()
    };
    ambient.install(|| {
        let workers = PanelWorkers::default();
        let before = workers.run(false, ids);
        assert_eq!(before.len(), 16);
        let first = workers.run(true, ids);
        assert_eq!(first.len(), 10);
        assert_eq!(workers.run(true, ids), first);
        assert!(before.is_disjoint(&first));
        assert_eq!(workers.run(false, ids), before);
    });
    let narrow = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    narrow.install(|| assert_eq!(PanelWorkers::default().run(true, ids), ids()));
}

#[test]
fn independent_panel_leaf_groups_keep_the_serial_result_order() {
    let source = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let mut families = vec![
        panel_line_family(0, 7, 1, 3, 0),
        panel_line_family(0, 9, -1, 3, 1),
        panel_line_family(0, 7, 1, 3, 0),
        panel_line_family(0, 9, -1, 3, 1),
    ];
    for family in &mut families[..2] {
        family.e[1].comps.push(konst(11, 1));
    }
    let groups = BTreeMap::from([
        ((TermKey(2), 2), vec![(2, 1), (3, 1)]),
        ((TermKey(2), 3), vec![(0, 1), (1, 1)]),
    ]);
    let changed = [true, false, false, true];
    let mut expected = Vec::new();
    for ((leaf, depth), mut ends) in groups.clone() {
        let table = cx.across(leaf).unwrap().unwrap();
        group_panel_ends(&families, &mut ends, depth, &changed, &table, &mut expected).unwrap();
    }
    let actual = batched_panel_leaf_pairs(
        &mut cx,
        &families,
        groups,
        &changed,
        &PanelWorkers::default(),
        false,
    )
    .unwrap();
    let rows = |pairs: Vec<PanelPair>| {
        pairs
            .into_iter()
            .map(|pair| (pair.ends(), pair.intersection().unwrap().axes(2).unwrap()))
            .collect::<Vec<_>>()
    };
    let actual = rows(actual);
    assert_eq!(
        actual.iter().map(|(ends, _)| *ends).collect::<Vec<_>>(),
        [[(2, 1), (3, 1)], [(0, 1), (1, 1)]]
    );
    assert_eq!(actual, rows(expected));
}

#[test]
fn separate_panel_placements_join_the_same_exact_slots_in_parallel() {
    let table = vec![
        Seg {
            lo: 0,
            n: 1,
            base: 1,
            step: 0,
        },
        Seg {
            lo: 1,
            n: 1,
            base: 0,
            step: 0,
        },
    ];
    for (step, count) in [(0, 1), (1, 4)] {
        let placements = 8_193;
        let slot = (count - 1) as i64;
        let mut fams = Vec::new();
        for placement in 0..placements {
            fams.push(panel_line_family(placement, 0, step, count, 0));
            fams.push(panel_line_family(placement, slot, 0, 1, 1));
        }
        let mut ends = (0..fams.len()).rev().map(|x| (x, 1)).collect::<Vec<_>>();
        let mut pairs = Vec::new();
        group_panel_ends(&fams, &mut ends, 2, &[], &table, &mut pairs).unwrap();
        pairs.sort_unstable_by_key(PanelPair::order);
        assert_eq!(pairs.len(), placements as usize);
        for (placement, pair) in pairs.into_iter().enumerate() {
            assert_eq!(pair.ends(), [(placement * 2, 1), (placement * 2 + 1, 1)]);
            if count == 1 {
                assert!(pair.intersection().is_none());
            } else {
                assert_eq!(pair.intersection().unwrap().slot(0), Some(count - 1));
            }
        }
    }
}

#[test]
fn fixed_panel_columns_still_split_disjoint_varying_placements() {
    let table = [
        Seg {
            lo: 0,
            n: 1,
            base: 1,
            step: 0,
        },
        Seg {
            lo: 1,
            n: 1,
            base: 0,
            step: 0,
        },
    ];
    let placements = 8_193;
    let families = (0..placements)
        .flat_map(|placement| {
            (0..2).map(move |pin| {
                let mut row = panel_line_family(0, 0, 0, 2, pin);
                row.e[1].comps[0] = AffN {
                    base: 3 * placement,
                    coef: vec![1],
                };
                row.e[1].comps[1] = konst(7, 1);
                row
            })
        })
        .collect::<Vec<_>>();
    let mut ends = (0..families.len())
        .rev()
        .map(|n| (n, 1))
        .collect::<Vec<_>>();
    let mut expected = Vec::new();
    panel_pairs(&families, &ends, &[], &table, &mut expected).unwrap();
    let mut actual = Vec::new();
    group_panel_ends(&families, &mut ends, 2, &[], &table, &mut actual).unwrap();
    let ordered = |mut pairs: Vec<PanelPair>| {
        pairs.sort_by_key(PanelPair::order);
        pairs
            .into_iter()
            .map(|pair| (pair.ends(), pair.intersection().unwrap().axes(2).unwrap()))
            .collect::<Vec<_>>()
    };
    assert_eq!(expected.len(), placements as usize);
    assert_eq!(ordered(actual), ordered(expected));
}

#[test]
fn one_donor_replays_whole_points_after_its_exclusive_range() {
    let source = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let table = cx.across(TermKey(2)).unwrap().unwrap();
    let donor = panel_line_family(0, 0, 1, 3, 1)
        .map(&|column| {
            Ok(AffN {
                base: column.base,
                coef: vec![0, 0, column.coef[0]],
            })
        })
        .unwrap();
    let mut donor = donor;
    donor.dim = vec![1, 1, 3];
    for point in [2, 1] {
        let mut inputs = OrderedRoutes::default();
        inputs.push_unpacked(panel_line_family(0, 0, 1, 2, 0));
        inputs.push_unpacked(panel_line_family(0, point, 0, 1, 0));
        inputs.push_unpacked(donor.clone());
        let mut pairs = Vec::new();
        group_panel_ends(
            &inputs,
            &mut [(0, 1), (1, 1), (2, 1)],
            2,
            &[],
            &table,
            &mut pairs,
        )
        .unwrap();
        pairs.sort_by_key(PanelPair::order);
        let result = single_donor_match::close(&mut cx, &inputs, &pairs, false);
        if point == 1 {
            assert!(
                result.is_none(),
                "two claims overlap and leave an open slot"
            );
            continue;
        }
        let closed = result.unwrap();
        let routes: Vec<_> = closed.iter().map(|row| row.family().into_owned()).collect();
        let [range, point] = routes.as_slice() else {
            panic!("one two-slot closure and one point closure")
        };
        assert_eq!(range.dim, [2]);
        assert_eq!(point.dim, [1]);
        assert_eq!(point.a.comps[1].base, 2);
        assert_eq!(point.b.comps[1].base, 2);
        assert_eq!(point.hops[0].pin_in.as_ref().unwrap().base, 0);
        assert_eq!(point.hops[0].pin_out.as_ref().unwrap().base, 1);
    }
}

#[test]
fn a_panel_solves_each_opposite_end_pair_once() {
    let table = [
        Seg {
            lo: 0,
            n: 1,
            base: 1,
            step: 0,
        },
        Seg {
            lo: 1,
            n: 1,
            base: 0,
            step: 0,
        },
    ];
    let families = [
        panel_line_family(0, 0, 1, 4, 0),
        panel_line_family(0, 0, 1, 4, 1),
    ];
    for changed in [&[][..], &[true, false], &[false, true]] {
        let before = fabric_model::affine::run_pair_tests();
        let mut pairs = Vec::new();
        panel_pairs(&families, &[(0, 1), (1, 1)], changed, &table, &mut pairs).unwrap();
        assert_eq!(pairs.len(), 1);
        let pair = pairs.pop().unwrap();
        assert_eq!(pair.ends(), [(0, 1), (1, 1)]);
        assert_eq!(pair.intersection().unwrap().axes(2).unwrap().0, [4]);
        assert_eq!(fabric_model::affine::run_pair_tests() - before, 1);
    }
}

#[test]
fn panel_frontier_skips_unchanged_ends_in_one_overlap_component() {
    let table = [
        Seg {
            lo: 0,
            n: 1,
            base: 1,
            step: 0,
        },
        Seg {
            lo: 1,
            n: 1,
            base: 0,
            step: 0,
        },
    ];
    let active = 48;
    let mut fams = Vec::new();
    for i in 0..96 {
        let coord = (i * 2) as i64;
        let mut f = panel_line_family(coord, coord, 1, 3, 1);
        f.e[1].comps[0].coef = vec![1];
        if i == active {
            f.dim = vec![3, 2];
            f.e[1].comps[0].coef = vec![1, 0];
            f.e[1].comps[1].coef = vec![1, 0];
            f.e[1].pin = AffN {
                base: 0,
                coef: vec![0, 1],
            };
        }
        fams.push(f);
    }
    let mut ends = (0..fams.len()).rev().map(|i| (i, 1)).collect::<Vec<_>>();
    let mut changed = vec![false; fams.len()];
    changed[active] = true;
    for (another, expected_splits) in [(false, 3), (true, 6)] {
        changed[20] = another;
        let before = paths::PANEL_PIN_SPLITS.with(|n| n.get());
        let mut pairs = Vec::new();
        group_panel_ends(&fams, &mut ends, 2, &changed, &table, &mut pairs).unwrap();
        let mut actual = BTreeSet::new();
        for pair in pairs {
            let [(a, sa), (b, sb)] = pair.ends();
            assert_eq!((sa, sb), (1, 1));
            let (dim, slots) = pair
                .intersection()
                .unwrap()
                .axes(fams[a].dim.len() + fams[b].dim.len())
                .unwrap();
            for i in 0..dim[0] {
                let tuple = slots.iter().map(|slot| slot.at(&[i]).unwrap()).collect();
                assert!(actual.insert((a, b, tuple)));
            }
        }
        assert_eq!(
            actual,
            BTreeSet::from([
                (47, 48, vec![2, 0, 0]),
                (48, 48, vec![0, 0, 0, 1]),
                (48, 48, vec![1, 0, 1, 1]),
                (48, 48, vec![2, 0, 2, 1]),
                (48, 49, vec![2, 0, 0]),
            ])
        );
        assert_eq!(
            paths::PANEL_PIN_SPLITS.with(|n| n.get()) - before,
            expected_splits
        );
    }
}

#[test]
fn panel_frontier_splits_only_pins_that_can_meet_a_changed_end() {
    let table = [
        Seg {
            lo: 0,
            n: 1,
            base: 1,
            step: 0,
        },
        Seg {
            lo: 1,
            n: 1,
            base: 0,
            step: 0,
        },
        Seg {
            lo: 2,
            n: 1,
            base: 3,
            step: 0,
        },
        Seg {
            lo: 3,
            n: 1,
            base: 2,
            step: 0,
        },
    ];
    let mut fams = vec![panel_line_family(0, 0, 1, 4, 2); 96];
    fams[31].e[1].pin.base = 0;
    fams[59].e[1].pin.base = 1;
    let ends = (0..fams.len()).map(|i| (i, 1)).collect::<Vec<_>>();
    for active in [31, 59] {
        let mut changed = vec![false; fams.len()];
        changed[active] = true;
        let before = paths::PANEL_PIN_SPLITS.with(|n| n.get());
        let mut pairs = Vec::new();
        panel_pairs(&fams, &ends, &changed, &table, &mut pairs).unwrap();
        assert_eq!(pairs.len(), 1);
        let pair = pairs.pop().unwrap();
        assert_eq!(pair.ends(), [(31, 1), (59, 1)]);
        let (dim, slots) = pair.intersection().unwrap().axes(2).unwrap();
        assert_eq!(dim, [4]);
        for i in 0..4 {
            let expected = 3 - i as i64;
            assert_eq!(
                (slots[0].at(&[i]).unwrap(), slots[1].at(&[i]).unwrap()),
                (expected, expected)
            );
        }
        assert_eq!(paths::PANEL_PIN_SPLITS.with(|n| n.get()) - before, 2);
    }
}

#[test]
fn repeated_pin_shapes_reuse_splits_across_distinct_panel_placements() {
    let table = [
        Seg {
            lo: 0,
            n: 4,
            base: 11,
            step: -1,
        },
        Seg {
            lo: 8,
            n: 4,
            base: 3,
            step: -1,
        },
    ];
    let mut families = Vec::new();
    let mut changed = Vec::new();
    for placement in 0..2048 {
        for (side, pin) in [(0, 0), (1, 8)] {
            let mut family = panel_line_family(placement, 0, 0, 4, pin);
            family.e[1].pin.coef[0] = 1;
            families.push(family);
            changed.push(side == placement % 2);
        }
    }
    let ends = (0..families.len())
        .map(|index| (index, 1))
        .collect::<Vec<_>>();
    let mut pairs = Vec::new();
    let mut same_end = BTreeSet::new();
    let before = paths::PANEL_PIN_SPLITS.with(|count| count.get());
    materialized_panel_pairs(
        &families,
        &ends,
        &changed,
        &table,
        &mut pairs,
        &mut same_end,
    )
    .unwrap();
    assert!(same_end.is_empty());
    assert_eq!(pairs.len(), 2048);
    pairs.sort_by_key(PanelPair::order);
    for (placement, pair) in pairs.iter().enumerate() {
        assert_eq!(pair.ends(), [(2 * placement, 1), (2 * placement + 1, 1)]);
        let (dim, axes) = pair.intersection().unwrap().axes(2).unwrap();
        assert_eq!(dim, [4]);
        let slots = (0..4)
            .map(|slot| [axes[0].at(&[slot]).unwrap(), axes[1].at(&[slot]).unwrap()])
            .collect::<BTreeSet<_>>();
        assert_eq!(slots, BTreeSet::from([[0, 3], [1, 2], [2, 1], [3, 0]]));
    }
    assert_eq!(
        paths::PANEL_PIN_SPLITS.with(|count| count.get()) - before,
        2
    );
}

#[test]
fn panel_key_geometry_follows_unchanged_families_in_both_join_directions() {
    let table = [
        Seg {
            lo: 0,
            n: 4,
            base: 11,
            step: -1,
        },
        Seg {
            lo: 8,
            n: 4,
            base: 3,
            step: -1,
        },
    ];
    let family = |placement, pin| {
        let mut family = panel_line_family(placement, 0, 0, 4, pin);
        family.e[1].pin.coef[0] = 1;
        family
    };
    let mut first = OrderedRoutes::default();
    for (placement, pin) in [(7, 0), (9, 0), (7, 8)] {
        first.push_unpacked(family(placement, pin));
    }
    let match_rows = |source: &dyn PanelSource, len: usize, changed: &[bool]| {
        let ends: Vec<_> = (0..len).map(|index| (index, 1)).collect();
        let mut pairs = Vec::new();
        let mut same_end = BTreeSet::new();
        materialized_panel_pairs(source, &ends, changed, &table, &mut pairs, &mut same_end)
            .unwrap();
        assert!(same_end.is_empty());
        pairs
            .into_iter()
            .map(|pair| {
                let ends = pair.ends();
                let (dim, cols) = pair.intersection().unwrap().axes(2).unwrap();
                assert_eq!(dim, [4]);
                (ends, cols)
            })
            .collect::<Vec<_>>()
    };
    let mut cache = PanelRoundKeys::default();
    cache.advance(4096);
    let initial = CachedPanelSource {
        routes: &first,
        keys: &cache.current,
    };
    assert_eq!(match_rows(&initial, 3, &[true, true, false]).len(), 1);
    let first_key_addresses: Vec<_> = (0..3)
        .map(|index| cache.current[index][1].get().unwrap().as_ref() as *const _)
        .collect();
    for old in 0..3 {
        cache.carry(old, old + 1);
    }
    cache.advance(4096);
    for (old, address) in first_key_addresses.into_iter().enumerate() {
        let retained = cache.current[old + 1][1].get().unwrap();
        assert_eq!(retained.as_ref() as *const _, address);
    }
    assert!(cache.current[0][1].get().is_none());
    assert!(cache.current[4][1].get().is_none());

    let mut second = OrderedRoutes::default();
    for (placement, pin) in [(9, 8), (7, 0), (9, 0), (7, 8), (7, 8), (7, 4)] {
        second.push_unpacked(family(placement, pin));
    }
    let retained = CachedPanelSource {
        routes: &second,
        keys: &cache.current,
    };
    let changed = [true, false, false, false, true, true];
    let splits = || paths::PANEL_PIN_SPLITS.with(|count| count.get());
    let before = splits();
    let actual = match_rows(&retained, 6, &changed);
    assert_eq!(splits() - before, 3);
    assert_eq!(actual, match_rows(&second, 6, &changed));
    assert_eq!(
        actual.iter().map(|(ends, _)| *ends).collect::<Vec<_>>(),
        [[(0, 1), (2, 1)], [(1, 1), (4, 1)]]
    );
    for (_, slots) in actual {
        let pairs: BTreeSet<_> = (0..4)
            .map(|slot| [slots[0].at(&[slot]).unwrap(), slots[1].at(&[slot]).unwrap()])
            .collect();
        assert_eq!(pairs, BTreeSet::from([[0, 3], [1, 2], [2, 1], [3, 0]]));
    }
}

#[test]
fn sparse_panel_frontier_excludes_unrelated_ends_before_interval_grouping() {
    let table = [
        Seg {
            lo: 0,
            n: 1,
            base: 1,
            step: 0,
        },
        Seg {
            lo: 1,
            n: 1,
            base: 0,
            step: 0,
        },
    ];
    let mut families = Vec::new();
    for placement in 0..96 {
        for (start, pin) in [(0, 0), (1, 1)] {
            let mut family = panel_line_family(placement * 8 + start, start, 1, 3, pin);
            family.e[1].comps[0].coef[0] = 1;
            families.push(family);
        }
    }
    let mut ends = (0..families.len())
        .rev()
        .map(|n| (n, 1))
        .collect::<Vec<_>>();
    let mut changed = vec![false; families.len()];
    changed[97] = true;
    let mut pairs = Vec::new();
    paths::PANEL_INTERVAL_ENDS.with(|count| count.set(0));
    group_panel_ends(&families, &mut ends, 2, &changed, &table, &mut pairs).unwrap();
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].ends(), [(96, 1), (97, 1)]);
    let (dim, axes) = pairs[0].intersection().unwrap().axes(2).unwrap();
    assert_eq!(dim, [2]);
    let positions = (0..dim[0])
        .map(|i| [axes[0].at(&[i]).unwrap(), axes[1].at(&[i]).unwrap()])
        .collect::<BTreeSet<_>>();
    assert_eq!(positions, BTreeSet::from([[1, 0], [2, 1]]));
    assert_eq!(paths::PANEL_INTERVAL_ENDS.with(|count| count.get()), 0);
}

#[test]
fn disjoint_panel_intervals_skip_unchanged_affine_keys() {
    let table = [
        Seg {
            lo: 0,
            n: 1,
            base: 1,
            step: 0,
        },
        Seg {
            lo: 1,
            n: 1,
            base: 0,
            step: 0,
        },
    ];
    let mut fams = Vec::new();
    for placement in (0..96).rev() {
        for (start, pin) in [(0, 0), (1, 1)] {
            let mut f = panel_line_family(placement * 8 + start, start, 1, 3, pin);
            f.e[1].comps[0].coef = vec![1];
            fams.push(f);
        }
    }
    let mut within = panel_line_family(1000, 0, 1, 3, 0);
    within.dim = vec![3, 2];
    within.e[1].comps[0].coef = vec![1, 0];
    within.e[1].comps[1].coef = vec![1, 0];
    within.e[1].pin.coef = vec![0, 1];
    fams.push(within);
    let mut ends = (0..fams.len()).rev().map(|n| (n, 1)).collect::<Vec<_>>();
    let mut changed = vec![false; fams.len()];
    changed[97] = true;
    let before = paths::PANEL_PIN_SPLITS.with(|n| n.get());
    let mut pairs = Vec::new();
    group_panel_ends(&fams, &mut ends, 2, &changed, &table, &mut pairs).unwrap();
    assert_eq!(pairs.len(), 1);
    let pair = pairs.pop().unwrap();
    assert_eq!(pair.ends(), [(96, 1), (97, 1)]);
    let (dim, slots) = pair.intersection().unwrap().axes(2).unwrap();
    let mut actual = (0..dim[0])
        .map(|i| (slots[0].at(&[i]).unwrap(), slots[1].at(&[i]).unwrap()))
        .collect::<Vec<_>>();
    actual.sort_unstable();
    assert_eq!(actual, [(1, 0), (2, 1)]);
    let split_calls = paths::PANEL_PIN_SPLITS.with(|n| n.get()) - before;
    assert_eq!(
        split_calls, 2,
        "only the affected placement cluster needs affine keys"
    );

    let mut baseline = Vec::new();
    panel_pairs(&fams, &ends, &[], &table, &mut baseline).unwrap();
    group_panel_ends(&fams, &mut ends, 2, &[], &table, &mut pairs).unwrap();
    let ordered = |mut rows: Vec<PanelPair>| {
        rows.sort_by_key(PanelPair::order);
        rows.into_iter()
            .map(|pair| {
                let [(a, sa), (b, sb)] = pair.ends();
                let rank = fams[a].dim.len() + fams[b].dim.len();
                (
                    a,
                    sa,
                    b,
                    sb,
                    pair.intersection().unwrap().axes(rank).unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(pairs.len(), 97);
    let selected = ordered(pairs);
    assert_eq!(selected, ordered(baseline));
    let (a, _, b, _, (dim, slots)) = selected.last().unwrap();
    assert_eq!((*a, *b), (192, 192));
    let self_pairs = (0..dim[0])
        .map(|i| slots.iter().map(|slot| slot.at(&[i]).unwrap()).collect())
        .collect::<BTreeSet<Vec<_>>>();
    assert_eq!(
        self_pairs,
        BTreeSet::from([vec![0, 0, 0, 1], vec![1, 0, 1, 1], vec![2, 0, 2, 1]])
    );
}

#[test]
fn panel_groups_keep_variable_axes_and_partial_affine_overlaps() {
    let panel = TermKey(2);
    let source = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &source,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let family = panel_line_family;
    let overlapping = vec![
        family(5, 10, 1, 3, 0),
        family(5, 11, 1, 2, 1),
        family(5, 16, 0, 1, 0),
        family(5, 16, 0, 1, 1),
        family(5, 10, 0, 1, 1),
    ];
    let mut ends: Vec<_> = (0..overlapping.len()).map(|index| (index, 1)).collect();
    let mut pairs = Vec::new();
    let table = cx.across(panel).unwrap().unwrap();
    group_panel_ends(&overlapping, &mut ends, 2, &[], &table, &mut pairs).unwrap();
    let matches: BTreeSet<_> = pairs
        .iter()
        .map(|pair| {
            let [(a, _), (b, _)] = pair.ends();
            (a, b, pair.intersection().is_none())
        })
        .collect();
    assert_eq!(
        matches,
        BTreeSet::from([(0, 1, false), (0, 4, false), (2, 3, true)])
    );
    let scalar_matrices = pairs.iter().filter(|pair| {
            matches!(pair.intersection().as_deref(), Some(PanelIntersection::Range(m)) if m.count.iter().all(|&n| n == 1))
        }).count();
    assert_eq!(
        scalar_matrices, 0,
        "a fully fixed slice needs only its original slot indices"
    );
    let matches_families = |pair: &PanelPair| {
        let [(a, _), (b, _)] = pair.ends();
        (a, b)
    };
    let selected = pairs
        .iter()
        .find(|pair| matches_families(pair) == (0, 4))
        .unwrap();
    assert!(
        matches!(
            selected.intersection().as_deref(),
            Some(PanelIntersection::Slot { index: 0, .. })
        ),
        "the point meets the line at its original zero slot without a heap tuple"
    );
    for changed in [0, 4] {
        let mut delta = [false; 5];
        delta[changed] = true;
        let mut subset = Vec::new();
        group_panel_ends(&overlapping, &mut ends, 2, &delta, &table, &mut subset).unwrap();
        let actual = subset.iter().map(matches_families).collect::<BTreeSet<_>>();
        let expected = matches
            .iter()
            .filter(|&&(left, right, _)| left == changed || right == changed)
            .map(|&(left, right, _)| (left, right))
            .collect();
        assert_eq!(actual, expected);
    }
    let splits = || paths::PANEL_PIN_SPLITS.with(|n| n.get());
    let before = splits();
    join_panels(
        &mut cx,
        vec![family(5, 10, 2, 3, 0), family(5, 12, 1, 2, 1)],
    )
    .unwrap();
    let affine_splits = splits() - before;
    assert!(affine_splits > 0);
    let before = splits();
    let joined = join_panels(
        &mut cx,
        vec![
            family(5, 10, 2, 3, 0),
            family(5, 12, 1, 2, 1),
            family(6, 12, 0, 1, 0),
            family(6, 12, 0, 1, 1),
            family(7, 12, 0, 1, 1),
        ],
    )
    .unwrap();
    let mixed_splits = splits() - before;
    let mut closed = BTreeSet::new();
    let mut open = BTreeSet::new();
    for strand in &joined {
        let points = strand.dim.iter().fold(vec![Vec::new()], |prefixes, &n| {
            prefixes
                .into_iter()
                .flat_map(|prefix| {
                    (0..n).map(move |i| {
                        let mut point = prefix.clone();
                        point.push(i);
                        point
                    })
                })
                .collect()
        });
        for point in points {
            let path = |end: &FEnd| {
                end.comps
                    .iter()
                    .map(|coordinate| coordinate.at(&point).unwrap())
                    .collect::<Vec<_>>()
            };
            let [a, b] = &strand.e;
            assert_eq!(path(a), path(b));
            assert_eq!(a.kind, Kind::Dev);
            if strand.hops.is_empty() {
                assert_eq!(b.kind, Kind::Panel(panel));
                assert!(open.insert((path(b), b.pin.at(&point).unwrap())));
            } else {
                assert_eq!(b.kind, Kind::Dev);
                assert_eq!(strand.hops.len(), 1);
                assert_eq!(a.pin.at(&point).unwrap(), 0);
                assert_eq!(b.pin.at(&point).unwrap(), 1);
                assert!(closed.insert(path(a)));
            }
        }
    }
    assert_eq!(closed, BTreeSet::from([vec![5, 12], vec![6, 12]]));
    assert_eq!(
        open,
        BTreeSet::from([
            (vec![5, 10], 0),
            (vec![5, 14], 0),
            (vec![5, 13], 1),
            (vec![7, 12], 1)
        ])
    );
    assert_eq!(
        mixed_splits, affine_splits,
        "isolated singleton panel ends entered the affine join"
    );
}

#[test]
fn one_family_joins_opposite_pins_at_each_panel_once() {
    let groups = 131_072;
    let panel = TermKey(2);
    let group = AffN {
        base: 0,
        coef: vec![1, 0],
    };
    let side = AffN {
        base: 0,
        coef: vec![0, 1],
    };
    let src = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &src,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let row = Fam {
        dim: vec![groups, 2],
        e: [
            FEnd {
                kind: Kind::Dev,
                leaf: TermKey(1),
                port: String::new(),
                cell: None,
                comps: vec![group.clone(), side.clone()],
                pin: konst(0, 2),
            },
            FEnd {
                kind: Kind::Panel(panel),
                leaf: panel,
                port: String::new(),
                cell: None,
                comps: vec![group.clone()],
                pin: side.clone(),
            },
        ],
        hops: vec![Hop {
            cell_path: vec![group, side],
            ty: TermKey(3),
            cable: true,
            pin_in: None,
            pin_out: None,
        }],
    };
    let before = enumerated_values();
    let joined = join_panels(&mut cx, vec![row]).unwrap();
    assert_eq!(enumerated_values(), before);
    assert_eq!(joined.len(), 1);
    let f = &joined[0];
    assert_eq!(f.dim, vec![groups]);
    assert_eq!([f.e[0].kind, f.e[1].kind], [Kind::Dev, Kind::Dev]);
    assert_eq!(f.hops.len(), 3);
    let path = &f.e[0].comps[0];
    assert_eq!(path.coef[0].abs(), 1);
    assert_eq!(path.bounds(&f.dim).unwrap(), Some((0, groups as i64 - 1)));
    let left = vec![path.clone(), konst(0, 1)];
    let right = vec![path.clone(), konst(1, 1)];
    assert_eq!(f.e[0].comps, left);
    assert_eq!(f.e[1].comps, right);
    assert_eq!(f.hops[0].cell_path, left);
    assert_eq!(f.hops[1].cell_path, vec![path.clone()]);
    assert_eq!(f.hops[2].cell_path, right);
}

#[test]
fn opposite_ends_join_disjoint_positions_of_one_family() {
    let panels = TermKey(2);
    let rank = AffN {
        base: 0,
        coef: vec![1, 0],
    };
    let side = AffN {
        base: 0,
        coef: vec![0, 1],
    };
    let groups = 32_768;
    let src = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &src,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let end = |base, pin| FEnd {
        kind: Kind::Panel(panels),
        leaf: panels,
        port: String::new(),
        cell: None,
        comps: vec![
            rank.clone(),
            AffN {
                base,
                coef: side.coef.clone(),
            },
        ],
        pin: konst(pin, 2),
    };
    let row = Fam {
        dim: vec![groups, 2],
        e: [end(1, 0), end(0, 1)],
        hops: vec![Hop {
            cell_path: vec![rank.clone(), side.clone()],
            ty: TermKey(3),
            cable: true,
            pin_in: None,
            pin_out: None,
        }],
    };
    let before = enumerated_values();
    let joined = join_panels(&mut cx, vec![row.clone()]).unwrap();
    assert_eq!(enumerated_values(), before);
    assert_eq!(joined.len(), 1);
    let f = &joined[0];
    assert_eq!(f.dim, vec![groups]);
    let rank = &f.e[0].comps[0];
    assert_eq!(rank.coef[0].abs(), 1);
    assert_eq!(rank.bounds(&f.dim).unwrap(), Some((0, groups as i64 - 1)));
    let path_at = |side| vec![rank.clone(), konst(side, 1)];
    assert_eq!(f.e[0].comps, path_at(0));
    assert_eq!(f.e[1].comps, path_at(2));
    assert_eq!([f.e[0].pin.base, f.e[1].pin.base], [1, 0]);
    assert_eq!(
        f.hops.iter().map(|hop| &hop.cell_path).collect::<Vec<_>>(),
        vec![&path_at(0), &path_at(1), &path_at(1)]
    );
    let mut cycle = row;
    cycle.e[0].comps[1].base = 0;
    let error = join_panels(&mut cx, vec![cycle]).unwrap_err();
    assert!(error.to_string().contains("overlap"), "{error:#}");
}

#[test]
fn panel_join_preserves_the_off_diagonal_families() {
    let end = |kind, pin, comps: Vec<AffN>| FEnd {
        kind,
        leaf: TermKey(2),
        port: String::new(),
        cell: None,
        pin: AffN {
            base: pin,
            coef: vec![0; comps[0].coef.len()],
        },
        comps,
    };
    let axis = |coef: Vec<i64>| AffN { base: 0, coef };
    let square = vec![axis(vec![1, 0]), axis(vec![0, 1])];
    let diagonal = vec![axis(vec![1]), axis(vec![1])];
    let src = Mock {
        cells: Vec::new(),
        across: vec![(0, 1), (1, 0)],
    };
    let mut cx = Cx {
        src: &src,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let width = 8;
    let families = vec![
        Fam {
            dim: vec![width, width],
            e: [
                end(Kind::Dev, 0, square.clone()),
                end(Kind::Panel(TermKey(2)), 0, square),
            ],
            hops: Vec::new(),
        },
        Fam {
            dim: vec![width],
            e: [
                end(Kind::Panel(TermKey(2)), 1, diagonal.clone()),
                end(Kind::Dev, 1, diagonal),
            ],
            hops: Vec::new(),
        },
    ];
    let before = enumerated_values();
    let joined = join_panels(&mut cx, families).unwrap();
    assert_eq!(enumerated_values(), before);
    let mut points = BTreeSet::new();
    for fam in &joined {
        let total = fam.dim.iter().product();
        for mut i in 0..total {
            let at: Vec<_> = fam
                .dim
                .iter()
                .map(|n| {
                    let d = i % n;
                    i /= n;
                    d
                })
                .collect();
            let [x, y] = fam.e[0].comps.as_slice() else {
                panic!("missing path coordinates")
            };
            assert!(points.insert((
                x.at(&at).unwrap(),
                y.at(&at).unwrap(),
                fam.e[1].kind == Kind::Dev
            )));
        }
    }
    let width = width as i64;
    let expected = (0..width)
        .flat_map(|x| (0..width).map(move |y| (x, y, x == y)))
        .collect();
    assert_eq!(points, expected);
}

/// Two panels in series with a shuffle `[1, 2, 0]`, as in the designer-shuffle example:
/// device i -- patch -- panel A front i; A back i -- trunk -- B front i; B back i -- patch --
/// device i'. The edges are emitted per position, as the cells of a generate loop are.
#[test]
fn two_shuffle_panels_in_series_join_into_full_links() {
    // cells: 0..3 left devices (type 1), 3..6 right devices, 6 panel A, 7 panel B
    // (type 2, pins 0..2 front, 3..5 back), 8.. the nine cables (type 3)
    let mut cells = vec![1u32; 6];
    cells.extend([2, 2]);
    cells.extend(vec![3u32; 9]);
    let shuffle = [1u32, 2, 0];
    let mut across = Vec::new();
    for (f, b) in shuffle.iter().enumerate() {
        across.push((f as u32, 3 + b));
        across.push((3 + b, f as u32));
    }
    let mock = Mock { cells, across };
    let mut list = Vec::new();
    let mut cable = 8u32;
    for i in 0..3u32 {
        let mut edge = |a: (u32, i64), b: (u32, i64)| {
            list.push(Edge::new(
                "cable",
                Link::Int(i64::from(cable)),
                End::at(&[a.0], a.1),
                End::at(&[b.0], b.1),
            ));
            cable += 1;
        };
        edge((i, 0), (6, i64::from(i)));
        edge((6, 3 + i64::from(i)), (7, i64::from(i)));
        edge((7, 3 + i64::from(i)), (3 + i, 0));
    }
    let edges = BTreeMap::from([(TermKey(0), list)]);
    let (fams, _) = closed_families(&mock, &edges).unwrap();
    // left i -> A front i -> A back s(i) -> B front s(i) -> B back s(s(i)) -> right s(s(i))
    let mut want = BTreeSet::new();
    for i in 0..3usize {
        let j = shuffle[shuffle[i] as usize] as usize;
        let (a, b): (End2, End2) = ((vec![i as i64], 0), (vec![3 + j as i64], 0));
        want.insert(if a <= b { (a, b) } else { (b, a) });
    }
    assert_eq!(unfolded(&fams), want);
    let streamed = edges
        .into_iter()
        .map(|(term, edges)| {
            let mut packer = super::super::runs::EdgePacker::new(i64::from(term.0));
            for edge in edges {
                packer.push(edge);
            }
            (term, packer.finish_runs())
        })
        .collect();
    let (streamed, _) = closed_families_from_runs(&mock, &streamed).unwrap();
    assert_eq!(unfolded(&streamed), want);
}
