use super::*;

#[cfg(test)]
mod packed_chain_range_tests {
    use super::super::{ordinary_chain, BorrowedChainRows, TermGraphs, Val};
    use crate::term_graph::runs::{pack_chains, Edge, End, Link};
    use std::collections::BTreeMap;

    #[test]
    fn separated_chain_ranges_preserve_owners_order_and_invalid_endpoints() {
        let mut graph = TermGraphs::default();
        let mut expected = BTreeMap::new();
        for (index, (owner, link)) in [(3, 17), (4, 12), (3, 24), (3, 25), (3, 42), (4, 19)]
            .into_iter()
            .enumerate()
        {
            let edge = Edge::new("cable", Link::Int(link), End::at(&[1], 0), End::at(&[2], 0));
            let mut rows = pack_chains(owner, &[edge]);
            let mut row = rows.pop().unwrap();
            // Leave a hole in term 3's ordinary rows, as a ranked chain does.
            if index != 3 {
                expected.entry(owner).or_insert_with(Vec::new).push(link);
            }
            if index == 5 {
                row[3] = Val::text("invalid");
            }
            graph.push("tg_chain", row);
        }
        let table = graph.packed("tg_chain");
        let mut ranges = BorrowedChainRows {
            table,
            ranges: BTreeMap::new(),
        };
        for (index, row) in table.iter().enumerate().filter(|(index, _)| *index != 3) {
            ranges.record(row.int("term").unwrap(), index);
        }
        for (term, links) in expected {
            let actual: Vec<_> = ranges
                .for_term(term)
                .map(|row| row.int("link").unwrap())
                .collect();
            assert_eq!(actual, links);
        }
        let last = ranges.for_term(4).last().unwrap();
        let error = ordinary_chain(last).unwrap_err();
        assert!(error
            .to_string()
            .contains("tg_chain path has the cell index 'invalid'"));
    }
}

#[cfg(test)]
mod strand_interval_tests {
    use super::super::matched_chain_interval_n;
    use fabric_model::affine::Match;

    #[test]
    fn a_name_join_can_cover_a_dense_interval_but_not_its_sparse_bounds() {
        let mut part = Match {
            count: [3, 2, 1, 1],
            start: [2, 0, 0, 0],
            coef: [[-1, 0, 0, 0], [0, 1, 0, 0], [0; 4], [0; 4]],
        };
        assert_eq!(
            matched_chain_interval_n(&part.start, &part.count, &part.coef, &[3, 2]),
            Some((0, 6))
        );
        part.coef[1][1] = 2;
        assert_eq!(
            matched_chain_interval_n(&part.start, &part.count, &part.coef, &[3, 2]),
            None
        );
        assert_eq!(
            matched_chain_interval_n(
                &[0, 0, 1],
                &[3, 2, 2],
                &[vec![1, 0, 0], vec![0, 1, 0], vec![0, 0, 1]],
                &[3, 2, 4]
            ),
            Some((6, 18))
        );
    }
}

#[cfg(test)]
mod wire_run_tests {
    use super::super::{compress, DomainRow, LocalGraphs, TermRows, Wire};

    #[test]
    fn unrelated_nested_terminal_bands_do_not_export_the_gap() {
        use super::super::{ChainRow, ChainRun, End, RunEnd, VertexRow};
        use crate::term_graph::connectivity::KIND_VERTEX;

        let term = TermRows {
            id: 2,
            vertices: vec![VertexRow {
                pin: Some(0),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut wrapper = TermRows {
            id: 1,
            cells: vec![3; 64],
            ..Default::default()
        };
        for cell in [0, 1, 62, 63] {
            wrapper.cells[cell] = 2;
        }
        let end = |cell| End {
            path: vec![0, cell],
            pin: 0,
        };
        let mut rows = vec![
            TermRows {
                id: 0,
                cells: vec![1],
                chains: vec![
                    ChainRow {
                        a: end(0),
                        b: end(1),
                        ..Default::default()
                    },
                    ChainRow {
                        a: end(62),
                        b: end(63),
                        link: 1,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            wrapper,
            term,
            TermRows {
                id: 3,
                ..Default::default()
            },
        ];
        let check_components = |graph: &LocalGraphs| {
            let summary = graph.physical_components();
            let physical: Vec<_> = summary
                .closed_by_counts
                .iter()
                .filter_map(|(counts, &copies)| {
                    counts.get(&(KIND_VERTEX, 0)).map(|&size| (size, copies))
                })
                .collect();
            assert_eq!(
                physical,
                [(2, 2)],
                "both authentic pairs must stay connected"
            );
        };
        let graph = LocalGraphs::from_rows(&rows, 0).unwrap();
        check_components(&graph);
        assert_eq!(graph.terms[graph.root].vertices, 4);
        assert_eq!(graph.terms[graph.ids[&1]].ports.len(), 4);

        // An affine endpoint crosses the separation. Both placements still
        // use exactly the original terminals and their own cable identities.
        rows[0].chains.clear();
        let moving = |cell| RunEnd {
            path: vec![0, cell],
            pstep: vec![0, 62],
            ..Default::default()
        };
        rows[0].chain_runs.push(ChainRun {
            a: moving(0),
            b: moving(1),
            n: 2,
            outer: 1,
            l_step: 1,
            ..Default::default()
        });
        check_components(&LocalGraphs::from_rows(&rows, 0).unwrap());
    }

    #[test]
    fn owned_rows_keep_the_graph_and_validation_order() {
        let rows = vec![
            TermRows {
                id: 3,
                ..Default::default()
            },
            TermRows {
                id: 7,
                cells: vec![3, 3],
                domains: vec![DomainRow {
                    first: vec![0],
                    last: vec![1],
                    weight: 1,
                    ..Default::default()
                }],
                ..Default::default()
            },
        ];
        let borrowed = LocalGraphs::from_rows(&rows, 7).unwrap();
        let owned = LocalGraphs::from_owned_rows(rows.clone(), 7).unwrap();
        assert_eq!(format!("{borrowed:?}"), format!("{owned:?}"));

        let mut duplicate = rows.clone();
        duplicate[0].id = 7;
        let mut child = rows.clone();
        child[1].cells.push(2);
        let mut cyclic = rows.clone();
        cyclic[0].cells.push(7);
        let mut domain = rows.clone();
        domain[1].domains[0].last.clear();
        for (rows, root, expected) in [
            (duplicate, 2, "term 7 appears twice"),
            (rows, 2, "the root term 2 has no rows"),
            (child, 7, "a cell of term 7 places unknown term 2"),
            (cyclic, 7, "the cells of the terms are cyclic"),
            (
                domain,
                7,
                "term 7: a domain row has 1 first and 0 last cells",
            ),
        ] {
            let borrowed = LocalGraphs::from_rows(&rows, root).unwrap_err();
            let owned = LocalGraphs::from_owned_rows(rows, root).unwrap_err();
            assert_eq!(format!("{borrowed:#}"), expected);
            assert_eq!(format!("{owned:#}"), expected);
        }
    }

    #[test]
    fn cell_wires_compress_in_one_pass_with_exact_run_boundaries() {
        let rows = [
            [Some(9), None, Some(20)],
            [Some(7), None, Some(20)],
            [Some(5), None, Some(20)],
            [Some(4), None, Some(22)],
            [Some(3), Some(8), None],
            [Some(3), Some(9), None],
            [None, None, None],
            [None, None, None],
        ];
        let runs = compress(rows.into_iter().map(Vec::from));
        let actual: Vec<_> = runs
            .into_iter()
            .map(|r| (r.start, r.len, r.wires))
            .collect();
        let wire = |base, step| Some(Wire { base, step });
        assert_eq!(
            actual,
            vec![
                (0, 3, vec![wire(9, -2), None, wire(20, 0)]),
                (3, 1, vec![wire(4, 0), None, wire(22, 0)]),
                (4, 2, vec![wire(3, 0), wire(8, 1), None]),
                (6, 2, vec![None; 3]),
            ]
        );
        assert!(compress(std::iter::empty()).is_empty());
        let empty_ports = compress((0..3).map(|_| Vec::new()));
        assert_eq!(empty_ports.len(), 1);
        assert_eq!((empty_ports[0].start, empty_ports[0].len), (0, 3));
        assert!(empty_ports[0].wires.is_empty());
    }
}

thread_local! {
    pub(super) static DEGREE_ROW_FOLDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod degree_incidence_tests {
    use super::*;

    #[test]
    fn physical_pin_degrees_include_forwarding_and_distinguish_unequal_ports() {
        use fabric_model::normalized::TermKey;

        let switch = TermRows {
            id: 0,
            vertices: (0..3)
                .map(|idx| VertexRow {
                    idx,
                    pin: (idx < 2).then_some(idx),
                    physical_kind: if idx < 2 {
                        PhysicalKind::Port
                    } else {
                        PhysicalKind::Crossbar
                    },
                    class: VClass::Switching,
                    tier: Some(TierRole::Leaf),
                    ..Default::default()
                })
                .collect(),
            forwarding: vec![(0, 2), (1, 2)],
            ..Default::default()
        };
        let graph = LocalGraphs::from_rows(&[switch], 0).unwrap();
        let mut pins = BTreeMap::from([((TermKey(0), 0), 2), ((TermKey(0), 1), 2)]);
        let equal = graph.degrees_with_cable_pins(&pins).unwrap().unwrap();
        assert_eq!(equal.cabled_switch_degrees, BTreeSet::from([3]));
        assert!(equal.uniform_cabled_switch_degree());
        pins.insert((TermKey(0), 1), 4);
        let unequal = graph.degrees_with_cable_pins(&pins).unwrap().unwrap();
        assert_eq!(unequal.cabled_switch_degrees, BTreeSet::from([3, 5]));
        assert!(!unequal.uniform_cabled_switch_degree());
        pins.insert((TermKey(0), 2), 1);
        assert!(graph.degrees_with_cable_pins(&pins).unwrap().is_none());
    }

    #[test]
    fn cabled_switch_profiles_count_partly_connected_placements() {
        let end = |cell, pin| End {
            path: vec![cell],
            pin,
        };
        let mut rows = [
            TermRows {
                id: 0,
                cells: vec![1, 1, 1, 2, 3, 4],
                chains: vec![
                    ChainRow {
                        link: 0,
                        a: end(0, 0),
                        b: end(1, 0),
                        ..Default::default()
                    },
                    ChainRow {
                        link: 1,
                        a: end(1, 1),
                        b: end(3, 0),
                        ..Default::default()
                    },
                ],
                link_name_runs: vec![
                    NameRun {
                        n: 1,
                        outer: 1,
                        target: 0,
                        path: vec![4],
                        ..Default::default()
                    },
                    NameRun {
                        n: 1,
                        outer: 1,
                        target: 1,
                        path: vec![5],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            TermRows {
                id: 1,
                vertices: (0..3)
                    .map(|idx| VertexRow {
                        idx,
                        pin: (idx < 2).then_some(idx),
                        physical_kind: if idx < 2 {
                            PhysicalKind::Port
                        } else {
                            PhysicalKind::Crossbar
                        },
                        class: VClass::Switching,
                        tier: Some(TierRole::Leaf),
                        ..Default::default()
                    })
                    .collect(),
                forwarding: vec![(0, 2), (1, 2)],
                ..Default::default()
            },
            TermRows {
                id: 2,
                vertices: vec![VertexRow {
                    idx: 0,
                    pin: Some(0),
                    physical_kind: PhysicalKind::Port,
                    class: VClass::Endpoint,
                    ..Default::default()
                }],
                ..Default::default()
            },
            TermRows {
                id: 3,
                cable_trace: Some(CableTraceFacts {
                    strands: 2,
                    ..Default::default()
                }),
                ..Default::default()
            },
            TermRows {
                id: 4,
                cable_trace: Some(CableTraceFacts {
                    strands: 16,
                    ..Default::default()
                }),
                ..Default::default()
            },
        ];
        let graph = LocalGraphs::from_rows(&rows, 0).unwrap();
        let switch = graph.ids[&1];
        assert_eq!(
            graph.cabled_switch_port_degrees().unwrap(),
            Some(BTreeMap::from([
                ((switch, 0), BTreeMap::from([(3, 2)])),
                ((switch, 1), BTreeMap::from([(17, 1)])),
            ]))
        );

        let mut duplicate = rows[0].chains[0].clone();
        duplicate.link = 2;
        rows[0].chains.push(duplicate);
        let mut duplicate_name = rows[0].link_name_runs[0].clone();
        duplicate_name.target = 2;
        rows[0].link_name_runs.push(duplicate_name);
        let graph = LocalGraphs::from_rows(&rows, 0).unwrap();
        assert!(graph.cabled_switch_port_degrees().unwrap().is_none());
    }

    #[test]
    fn a_nested_incidence_box_does_not_build_connectivity_rows() {
        let endpoint = |pin| RunEnd {
            path: vec![0, 1],
            pstep: vec![1, 0],
            pouter: vec![0, 2],
            pin,
            ..RunEnd::default()
        };
        let rows = [
            TermRows {
                id: 0,
                cells: vec![1, 1],
                chain_runs: vec![ChainRun {
                    n: 2,
                    outer: 2,
                    l_step: 1,
                    l_outer: 2,
                    a: endpoint(0),
                    b: endpoint(1),
                    ..ChainRun::default()
                }],
                domains: vec![DomainRow::run(
                    End {
                        path: vec![0, 1],
                        pin: 0,
                    },
                    1,
                    7,
                    KIND_ENDPOINT,
                    1,
                    "signal",
                )],
                ..TermRows::default()
            },
            TermRows {
                id: 1,
                cells: vec![2; 4],
                ..TermRows::default()
            },
            TermRows {
                id: 2,
                vertices: (0..2)
                    .map(|idx| VertexRow {
                        idx,
                        pin: Some(idx),
                        physical_kind: if idx == 0 {
                            PhysicalKind::Terminal
                        } else {
                            PhysicalKind::Port
                        },
                        class: if idx == 0 {
                            VClass::Endpoint
                        } else {
                            VClass::Switching
                        },
                        ..VertexRow::default()
                    })
                    .collect(),
                ..TermRows::default()
            },
        ];
        let graphs = LocalGraphs::from_rows(&rows, 0).unwrap();
        DEGREE_ROW_FOLDS.set(0);
        let degrees = graphs.physical_degree_tally(&[Some(2)], true).unwrap();
        // Two racks of four two-port units; two units in each rack carry a two-strand link.
        assert_eq!(degrees.histogram, BTreeMap::from([(0, 8), (2, 8)]));
        assert_eq!(degrees.endpoint_terminals, 2);
        assert_eq!(degrees.cabled_switch_degrees, BTreeSet::from([2]));
        assert_eq!(DEGREE_ROW_FOLDS.get(), 0);

        // A second public slot naming the same child vertex needs generic alias composition.
        let mut shared = graphs;
        let child = shared.ids[&1];
        let port = shared.terms[child].ports[0];
        shared.terms[child].ports.push(port);
        for placement in &mut shared.terms[shared.root].children {
            assert_eq!(placement.term, child);
            for wire in &mut placement.runs {
                wire.wires.push(None);
            }
        }
        let fallback = shared.physical_degree_tally(&[Some(2)], true).unwrap();
        assert_eq!(fallback.histogram, degrees.histogram);
        assert_eq!(fallback.endpoint_terminals, degrees.endpoint_terminals);
        assert_eq!(
            fallback.cabled_switch_degrees,
            degrees.cabled_switch_degrees
        );
        assert_eq!(DEGREE_ROW_FOLDS.get(), 1);
    }

    #[test]
    fn physical_degree_terms_batches_constant_unit_strands_and_rejects_mismatches() {
        let end = |cell, pin| End {
            path: vec![cell],
            pin,
        };
        let mut rows = vec![
            TermRows {
                id: 0,
                // cells: 0..=3 switches/endpoints (term 1), 4 = 2-strand cable (term 2),
                // 5 = 4-strand cable (term 3), 6 = 8-strand cable (term 4)
                cells: vec![1, 1, 1, 1, 2, 3, 4],
                chains: vec![
                    ChainRow {
                        link: 0,
                        a: end(0, 0),
                        b: end(1, 0),
                        ..Default::default()
                    },
                    ChainRow {
                        link: 5,
                        a: end(2, 0),
                        b: end(3, 0),
                        ..Default::default()
                    },
                ],
                chain_runs: vec![ChainRun {
                    n: 2,
                    outer: 1,
                    link: 2,
                    l_step: 1,
                    l_outer: 0,
                    a: RunEnd {
                        path: vec![0],
                        pstep: vec![1],
                        pouter: vec![0],
                        pin: 1,
                        ..RunEnd::default()
                    },
                    b: RunEnd {
                        path: vec![2],
                        pstep: vec![1],
                        pouter: vec![0],
                        pin: 1,
                        ..RunEnd::default()
                    },
                    ..ChainRun::default()
                }],
                link_name_runs: vec![
                    NameRun {
                        n: 1,
                        outer: 1,
                        target: 0,
                        path: vec![4],
                        ..Default::default()
                    },
                    NameRun {
                        n: 2,
                        outer: 1,
                        target: 2,
                        l_step: 1,
                        path: vec![5],
                        ..Default::default()
                    },
                    NameRun {
                        n: 1,
                        outer: 1,
                        target: 5,
                        path: vec![6],
                        ..Default::default()
                    },
                    // Out-of-range NameRun to exercise min_unit/max_unit pruning.
                    NameRun {
                        n: 1,
                        outer: 1,
                        target: 99,
                        path: vec![5],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            TermRows {
                id: 1,
                vertices: (0..2)
                    .map(|idx| VertexRow {
                        idx,
                        pin: Some(idx),
                        physical_kind: PhysicalKind::Port,
                        class: VClass::Switching,
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            },
            TermRows {
                id: 2,
                cable_trace: Some(CableTraceFacts {
                    strands: 2,
                    ..Default::default()
                }),
                ..Default::default()
            },
            TermRows {
                id: 3,
                cable_trace: Some(CableTraceFacts {
                    strands: 4,
                    ..Default::default()
                }),
                ..Default::default()
            },
            TermRows {
                id: 4,
                cable_trace: Some(CableTraceFacts {
                    strands: 8,
                    ..Default::default()
                }),
                ..Default::default()
            },
        ];
        let graph = LocalGraphs::from_rows(&rows, 0).unwrap();
        let tally = graph.physical_degree_tally(&[], true).unwrap();
        // Port 0 on cells 0,1 gets weight 2; port 0 on cells 2,3 gets weight 8;
        // port 1 on cells 0,1,2,3 gets weight 4.
        assert_eq!(tally.histogram, BTreeMap::from([(2, 2), (4, 4), (8, 2)]));
        assert_eq!(tally.cabled_switch_degrees, BTreeSet::from([2, 4, 8]));

        // Conflicting strand counts on the same constant unit must fail cleanly.
        rows[0].link_name_runs.push(NameRun {
            n: 1,
            outer: 1,
            target: 0,
            path: vec![6],
            ..Default::default()
        });
        let conflicting = LocalGraphs::from_rows(&rows, 0).unwrap();
        let err = match conflicting.physical_degree_tally(&[], true) {
            Ok(_) => panic!("conflicting strand counts must fail"),
            Err(err) => err,
        };
        assert!(
            err.to_string().contains("has no strand count"),
            "unexpected error: {err}"
        );
    }
}

#[cfg(test)]
#[test]
fn external_and_internal_incidence_remain_checked_through_placement_wires() {
    let endpoint = |id, node, class| VertexRow {
        idx: id,
        pin: Some(id),
        node,
        class,
        ..Default::default()
    };
    let leaf = TermRows {
        id: 2,
        vertices: vec![
            endpoint(0, PortNode::Plain, VClass::Endpoint),
            endpoint(1, PortNode::NvlinkPort, VClass::Blocked),
            endpoint(2, PortNode::NvSwitchPort, VClass::Blocked),
            endpoint(3, PortNode::Plain, VClass::Endpoint),
        ],
        forwarding: vec![(1, 2)],
        ..Default::default()
    };
    let mut root = TermRows {
        id: 1,
        cells: vec![2],
        cell_names: vec!["device".to_owned()],
        ..Default::default()
    };
    let separate = |root: &TermRows, leaf: &TermRows| {
        let graph = LocalGraphs::from_rows(&[root.clone(), leaf.clone()], root.id).unwrap();
        packet_and_internal_components_are_disjoint(&graph)
    };
    assert!(separate(&root, &leaf));
    root.chains.push(ChainRow {
        a: End {
            path: vec![0],
            pin: 0,
        },
        b: End {
            path: vec![0],
            pin: 1,
        },
        ..Default::default()
    });
    // The internal link still has the original typed ends. The new edge
    // reaches one of them through a placement proxy and makes the proof fail.
    assert!(!separate(&root, &leaf));
    root.chains.clear();
    root.internal_edges.push(InternalEdge {
        a: InternalEnd::Terminal(End {
            path: vec![0],
            pin: 0,
        }),
        b: InternalEnd::Terminal(End {
            path: vec![0],
            pin: 3,
        }),
        attrs: EdgeAttrs {
            relation: Some(Relation::InternalLink),
            ..Default::default()
        },
    });
    // A topology link between two aliased packet faces has no internal vertex.
    assert!(
        !separate(&root, &leaf),
        "topology wire joined two packet faces"
    );
    root.internal_edges.clear();
    let mut leaf = leaf;
    leaf.forwarding.push((0, 2));
    assert!(!separate(&root, &leaf));
}
