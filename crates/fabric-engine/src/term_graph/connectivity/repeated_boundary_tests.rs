use super::*;

fn consecutive_ports(width: u32, copies: u64, child: TermId) -> Placement {
    Placement {
        term: child,
        cells: copies,
        runs: vec![WireRun {
            start: 0,
            len: copies,
            wires: (0..width)
                .map(|port| {
                    Some(Wire {
                        base: i64::from(port),
                        step: i64::from(width),
                    })
                })
                .collect(),
        }],
    }
}

fn exported_wrapper(width: u32, copies: u64, child: TermId) -> LocalGraph {
    let vertices = width * copies as u32;
    LocalGraph {
        vertices,
        ports: (0..vertices).collect(),
        children: vec![consecutive_ports(width, copies, child)],
        ..LocalGraph::default()
    }
}

fn fixture() -> Vec<LocalGraph> {
    vec![
        LocalGraph {
            vertices: 50,
            edges: vec![(1, 4, 0), (0, 48, 1), (25, 36, 2)],
            edge_runs: vec![EdgeRun {
                a_base: 6,
                a_step: 2,
                a_outer: 0,
                b_base: 49,
                b_step: -3,
                b_outer: 0,
                count: 2,
                outer: 1,
                id_base: 3,
                id_step: 1,
                id_outer: 0,
                unit: None,
            }],
            weights: vec![
                (0, KIND_ENDPOINT, 0, 1),
                (2, KIND_ENDPOINT, 0, 1),
                (3, KIND_ENDPOINT, 0, 1),
                (7, KIND_ENDPOINT, 0, 1),
                (26, KIND_ENDPOINT, 1, 2),
                (37, KIND_ENDPOINT, 1, 1),
                (48, KIND_SOURCE, 0, 1),
            ],
            children: vec![consecutive_ports(24, 2, 1)],
            ..LocalGraph::default()
        },
        exported_wrapper(6, 4, 2),
        exported_wrapper(3, 2, 3),
        LocalGraph {
            vertices: 5,
            ports: vec![0, 1, 2],
            edges: vec![(0, 3, 0), (1, 3, 1), (2, 3, 2)],
            weights: vec![(3, KIND_SWITCH, 0, 1), (4, KIND_SWITCH, 1, 1)],
            ..LocalGraph::default()
        },
    ]
}

/// Read the original dense wiring of a reduced graph, including the physical
/// switch hub and the unexported switch in every child. Count its connected
/// components by traversing adjacency independently of the term composer.
fn flat_closed_signature(graphs: &[LocalGraph]) -> BTreeMap<Counts, u128> {
    flat_component_signature(graphs).1
}

fn flat_component_signature(graphs: &[LocalGraph]) -> (Vec<Class>, BTreeMap<Counts, u128>) {
    fn insert(
        graphs: &[LocalGraph],
        t: TermId,
        edges: &mut Vec<Vec<usize>>,
        weights: &mut Vec<Counts>,
    ) -> usize {
        let graph = &graphs[t];
        let base = edges.len();
        edges.resize_with(base + graph.vertices as usize, Vec::new);
        weights.resize_with(edges.len(), Counts::new);
        let link = |edges: &mut Vec<Vec<usize>>, a: usize, b: usize| {
            edges[a].push(b);
            edges[b].push(a);
        };
        for &(a, b, _) in &graph.edges {
            link(edges, base + a as usize, base + b as usize);
        }
        for run in &graph.edge_runs {
            for j in 0..run.outer as i64 {
                for i in 0..run.count as i64 {
                    let a = run.a_base + run.a_step * i + run.a_outer * j;
                    let b = run.b_base + run.b_step * i + run.b_outer * j;
                    link(edges, base + a as usize, base + b as usize);
                }
            }
        }
        for &(v, kind, domain, each) in &graph.weights {
            *weights[base + v as usize]
                .entry((kind, domain))
                .or_default() += u128::from(each);
        }
        for placement in &graph.children {
            for run in &placement.runs {
                for offset in 0..run.len {
                    let child = insert(graphs, placement.term, edges, weights);
                    for (&port, wire) in graphs[placement.term].ports.iter().zip(&run.wires) {
                        if let Some(wire) = wire {
                            let at = wire.base + wire.step * offset as i64;
                            link(edges, base + at as usize, child + port as usize);
                        }
                    }
                }
            }
        }
        base
    }

    let (mut edges, mut weights) = (Vec::new(), Vec::new());
    insert(graphs, 0, &mut edges, &mut weights);
    let mut exported = BTreeMap::<usize, Vec<u32>>::new();
    for (ordinal, &vertex) in graphs[0].ports.iter().enumerate() {
        exported
            .entry(vertex as usize)
            .or_default()
            .push(ordinal as u32);
    }
    let mut seen = vec![false; edges.len()];
    let mut classes = Vec::new();
    let mut census = BTreeMap::new();
    for vertex in 0..edges.len() {
        let mut pending = vec![vertex];
        let mut members = Counts::new();
        let mut ports = Vec::new();
        let mut has_vertex = false;
        while let Some(at) = pending.pop() {
            if std::mem::replace(&mut seen[at], true) {
                continue;
            }
            has_vertex = true;
            ports.extend(exported.get(&at).into_iter().flatten().copied());
            for (&key, &n) in &weights[at] {
                *members.entry(key).or_default() += n;
            }
            pending.extend(&edges[at]);
        }
        if !ports.is_empty() {
            ports.sort_unstable();
            classes.push(Class {
                ports,
                counts: members,
            });
        } else if has_vertex {
            *census.entry(members).or_default() += 1;
        }
    }
    classes.sort_by_key(|class| class.ports[0]);
    (classes, census)
}

#[test]
fn repeated_exported_switch_components_keep_every_root_component_without_cell_walks() {
    let graphs = fixture();
    let expected = Engine::over_rows().summarize(&graphs, 0, &[]);
    assert_eq!(expected.closed_by_counts, flat_closed_signature(&graphs));
    assert_eq!(expected.closed_pairs[&(KIND_ENDPOINT, 0)], 3);
    assert_eq!(expected.closed_pairs[&(KIND_ENDPOINT, 1)], 3);

    let mut engine = Engine::for_reachability();
    assert_eq!(engine.summarize(&graphs, 0, &[]), expected);
    assert_eq!(engine.walked, 0, "the boundary was listed by child cell");
}

#[test]
fn crossed_parent_slot_requires_the_exact_wires_instead_of_a_uniform_boundary() {
    let mut graphs = fixture();
    let expected = Engine::over_rows().summarize(&graphs, 0, &[]);
    graphs[0].children[0].runs[0].wires.swap(2, 8);
    let changed = Engine::over_rows().summarize(&graphs, 0, &[]);
    assert_eq!(changed.closed_by_counts, flat_closed_signature(&graphs));
    assert_ne!(changed.closed_by_counts, expected.closed_by_counts);
    let mut engine = Engine::for_reachability();
    assert_eq!(engine.summarize(&graphs, 0, &[]), changed);
    assert!(engine.walked > 0);
}

#[test]
fn the_fold_projects_explicit_edges_and_an_overlapping_fallback_into_the_same_roots() {
    let mut graphs = fixture();
    let root = &mut graphs[0];
    root.vertices += 3;
    for wire in root.children[0].runs[0].wires.iter_mut().flatten() {
        wire.base += 1;
    }
    let mut overlap = consecutive_ports(24, 2, 1);
    for wire in overlap.runs[0].wires.iter_mut().flatten() {
        wire.base += 4;
    }
    root.children.push(overlap);
    let mut engine = Engine::for_reachability();
    let ranks = engine
        .project_repeated_boundaries(&graphs, &graphs[0])
        .ranks;
    assert_eq!(ranks.removed(), 32);
    assert!(ranks.covers((0, 0)));
    assert!(!ranks.covers((1, 0)));
    assert_eq!(ranks.vertex(0), 0);
    assert_eq!(ranks.vertex(49), 17);
    let expected = Engine::over_rows().summarize(&graphs, 0, &[]);
    assert_eq!(expected.closed_by_counts, flat_closed_signature(&graphs));
    assert_eq!(engine.summarize(&graphs, 0, &[]), expected);
}

#[test]
fn unwired_siblings_keep_their_components_and_a_new_attachment_uses_ordinary_wiring() {
    let mut graphs = fixture();
    graphs[2].children.push(Placement {
        term: 4,
        cells: 7,
        runs: vec![WireRun {
            start: 0,
            len: 7,
            wires: vec![None],
        }],
    });
    graphs.push(LocalGraph {
        vertices: 2,
        ports: vec![0],
        weights: vec![(0, KIND_ENDPOINT, 3, 2), (1, KIND_SOURCE, 3, 1)],
        ..LocalGraph::default()
    });
    let expected = Engine::over_rows().summarize(&graphs, 0, &[]);
    assert_eq!(expected.closed_by_counts, flat_closed_signature(&graphs));
    assert_eq!(expected.closed_pairs[&(KIND_ENDPOINT, 3)], 56);
    let mut exact = Engine::for_reachability();
    assert_eq!(exact.summarize(&graphs, 0, &[]), expected);
    assert_eq!(exact.walked, 0);

    graphs[2].children[1].runs[0].wires[0] = Some(Wire { base: 0, step: 0 });
    let changed = Engine::over_rows().summarize(&graphs, 0, &[]);
    assert_eq!(changed.closed_by_counts, flat_closed_signature(&graphs));
    assert_ne!(changed.closed_by_counts, expected.closed_by_counts);
    let mut fallback = Engine::for_reachability();
    assert_eq!(fallback.summarize(&graphs, 0, &[]), changed);
    assert!(fallback.walked > 0);
}

#[test]
fn an_addressed_switch_seam_cut_keeps_the_original_cell_and_port() {
    let graphs = fixture();
    let failure = [Addr {
        path: vec![(0, 0), (0, 0), (0, 0)],
        target: Target::Edge(2),
    }];
    let expected = Engine::over_rows().summarize(&graphs, 0, &failure);
    assert_eq!(expected.closed_pairs[&(KIND_ENDPOINT, 0)], 1);
    assert_eq!(
        Engine::for_reachability().summarize(&graphs, 0, &failure),
        expected
    );
}

fn singleton_wrapper_fixture() -> Vec<LocalGraph> {
    let singleton = |ports, child| {
        let mut graph = exported_wrapper(ports, 1, child);
        for wire in graph.children[0].runs[0].wires.iter_mut().flatten() {
            wire.step = 0;
        }
        graph
    };
    let mut graphs = fixture();
    graphs[0].children = singleton(48, 5).children;
    graphs[2].children[0].term = 6;
    graphs.push(exported_wrapper(24, 2, 1));
    graphs.push(singleton(48, 4));
    graphs.push(singleton(3, 3));
    graphs
}

#[test]
fn singleton_wrappers_project_a_repeated_boundary_from_its_exact_wires() {
    let graphs = singleton_wrapper_fixture();
    let oracle = Engine::over_rows().summarize(&graphs, 0, &[]);
    assert_eq!(oracle.closed_by_counts, flat_closed_signature(&graphs));
    assert_eq!(oracle.closed_pairs[&(KIND_ENDPOINT, 0)], 3);
    assert_eq!(oracle.closed_pairs[&(KIND_ENDPOINT, 1)], 3);

    let mut engine = Engine::for_reachability();
    assert_eq!(engine.summarize(&graphs, 0, &[]), oracle);
    assert_eq!(
        engine.walked, 0,
        "a tiled boundary was listed through a singleton wrapper"
    );
}

#[test]
fn singleton_wrapper_open_or_unequal_boundaries_use_the_real_incidence() {
    let graphs = singleton_wrapper_fixture();
    let baseline = flat_closed_signature(&graphs);
    let mut opened = graphs.clone();
    opened[5].children[0].runs[0].wires[0] = None;
    let mut crossed = graphs.clone();
    crossed[5].children[0].runs[0].wires.swap(2, 8);
    let mut unequal = graphs;
    unequal[3].edges.pop();
    for (graphs, inner_walks) in [(opened, 0), (crossed, 0), (unequal, 8)] {
        let oracle = Engine::over_rows().summarize(&graphs, 0, &[]);
        assert_eq!(oracle.closed_by_counts, flat_closed_signature(&graphs));
        assert_ne!(oracle.closed_by_counts, baseline);
        let ranks = Engine::for_reachability()
            .project_repeated_boundaries(&graphs, &graphs[0])
            .ranks;
        assert!(
            !ranks.covers((0, 0)),
            "the unproved outer tile was accepted"
        );
        let mut engine = Engine::for_reachability();
        assert_eq!(engine.summarize(&graphs, 0, &[]), oracle);
        assert_eq!(engine.walked, inner_walks);
    }
}

fn singleton_attachment_fixture() -> Vec<LocalGraph> {
    vec![
        LocalGraph {
            vertices: 32,
            edge_runs: vec![EdgeRun {
                a_base: 20,
                a_step: 2,
                a_outer: 0,
                b_base: 31,
                b_step: -3,
                b_outer: 0,
                count: 2,
                outer: 1,
                id_base: 0,
                id_step: 1,
                id_outer: 0,
                unit: None,
            }],
            weights: vec![(0, KIND_ENDPOINT, 0, 1), (1, KIND_ENDPOINT, 0, 1)],
            children: vec![Placement {
                term: 1,
                cells: 8,
                runs: vec![WireRun {
                    start: 0,
                    len: 8,
                    wires: vec![
                        Some(Wire { base: 0, step: 2 }),
                        Some(Wire { base: 1, step: 2 }),
                        None,
                    ],
                }],
            }],
            ..LocalGraph::default()
        },
        LocalGraph {
            vertices: 5,
            ports: vec![0, 1, 2],
            weights: vec![(3, KIND_SWITCH, 1, 2)],
            ..LocalGraph::default()
        },
    ]
}

#[test]
fn inert_singletons_multiply_closed_components_without_listing_children() {
    let graphs = singleton_attachment_fixture();
    let oracle = Engine::over_rows().summarize(&graphs, 0, &[]);
    assert_eq!(oracle.closed_by_counts, flat_closed_signature(&graphs));
    assert_eq!(oracle.closed_by_counts[&Counts::new()], 44);
    assert_eq!(oracle.closed_counts[&(KIND_SWITCH, 1)], 16);

    let mut engine = Engine::for_reachability();
    assert_eq!(engine.summarize(&graphs, 0, &[]), oracle);
    assert_eq!(
        engine.walked, 0,
        "weightless one-port components were listed"
    );
}

#[test]
fn inert_singletons_leave_weighted_ports_and_multiport_relations_to_the_partition() {
    let graphs = singleton_attachment_fixture();
    let mut weighted = graphs.clone();
    weighted[1].weights.push((0, KIND_ENDPOINT, 0, 1));
    let mut joined = graphs;
    joined[1].edges.push((0, 1, 0));
    for graphs in [weighted, joined] {
        let oracle = Engine::over_rows().summarize(&graphs, 0, &[]);
        assert_eq!(oracle.closed_by_counts, flat_closed_signature(&graphs));
        assert_eq!(oracle.closed_pairs[&(KIND_ENDPOINT, 0)], 1);
        let mut engine = Engine::for_reachability();
        assert_eq!(engine.summarize(&graphs, 0, &[]), oracle);
        assert_eq!(engine.walked, 8);
    }
}

#[test]
fn open_parent_keeps_exported_ordinals_after_contracting_a_tiled_child() {
    let mut graphs = fixture();
    graphs[0].ports = vec![48, 12, 1, 8, 49, 20, 36];
    let oracle = Engine::over_rows().summarize(&graphs, 0, &[]);
    assert_eq!(
        (oracle.classes.clone(), oracle.closed_by_counts.clone()),
        flat_component_signature(&graphs)
    );

    let mut engine = Engine::for_reachability();
    assert_eq!(engine.summarize(&graphs, 0, &[]), oracle);
    assert_eq!(
        engine.walked, 0,
        "the open parent still listed the tiled child"
    );
}

fn open_parent_with_repeated_switch_ports() -> Vec<LocalGraph> {
    let mut root = fixture().remove(0);
    root.ports = vec![11, 8, 7, 10, 48, 6, 47, 9];
    root.children = vec![consecutive_ports(6, 8, 1)];
    vec![
        root,
        LocalGraph {
            vertices: 9,
            ports: (0..6).collect(),
            edges: vec![
                (0, 6, 0),
                (1, 6, 1),
                (2, 6, 2),
                (3, 7, 3),
                (4, 7, 4),
                (5, 7, 5),
            ],
            weights: vec![
                (6, KIND_SWITCH, 0, 1),
                (7, KIND_SWITCH, 0, 1),
                (8, KIND_SWITCH, 1, 1),
            ],
            ..LocalGraph::default()
        },
    ]
}

#[test]
fn open_parent_projects_direct_leaf_banks_and_retains_their_weights() {
    let graphs = open_parent_with_repeated_switch_ports();
    let oracle = Engine::over_rows().summarize(&graphs, 0, &[]);
    assert_eq!(
        (oracle.classes.clone(), oracle.closed_by_counts.clone()),
        flat_component_signature(&graphs)
    );
    assert_eq!(oracle.closed_counts[&(KIND_SWITCH, 1)], 8);

    let mut engine = Engine::for_reachability();
    assert_eq!(engine.summarize(&graphs, 0, &[]), oracle);
    assert_eq!(
        engine.walked, 0,
        "the open parent still listed the direct leaf bank"
    );
}

#[test]
fn open_parent_follows_crossed_leaf_wires_and_addressed_seam_cuts() {
    let mut graphs = open_parent_with_repeated_switch_ports();
    let original = Engine::over_rows().summarize(&graphs, 0, &[]);

    let failed = [Addr {
        path: vec![(0, 1)],
        target: Target::Edge(2),
    }];
    let cut = Engine::over_rows().summarize(&graphs, 0, &failed);
    assert_ne!(cut.classes, original.classes);
    assert_eq!(
        Engine::for_reachability().summarize(&graphs, 0, &failed),
        cut
    );

    graphs[0].children[0].runs[0].wires.swap(2, 5);
    let crossed = Engine::over_rows().summarize(&graphs, 0, &[]);
    assert_eq!(
        (crossed.classes.clone(), crossed.closed_by_counts.clone()),
        flat_component_signature(&graphs)
    );
    assert_ne!(crossed.classes, original.classes);
    let mut fallback = Engine::for_reachability();
    assert_eq!(fallback.summarize(&graphs, 0, &[]), crossed);
    assert_eq!(fallback.walked, 8);
}

fn interleaved_open_boundary() -> Vec<LocalGraph> {
    vec![
        LocalGraph {
            vertices: 28,
            ports: vec![19, 2, 3, 20, 4, 5, 1, 23, 12, 21],
            edges: vec![(1, 27, 0), (23, 12, 1)],
            weights: vec![
                (19, KIND_ENDPOINT, 0, 1),
                (2, KIND_ENDPOINT, 0, 1),
                (21, KIND_ENDPOINT, 0, 1),
            ],
            children: vec![Placement {
                term: 1,
                cells: 4,
                runs: vec![WireRun {
                    start: 0,
                    len: 4,
                    wires: [(19, 2), (20, 2), (2, 4), (3, 4), (4, 4), (5, 4)]
                        .into_iter()
                        .map(|(base, step)| Some(Wire { base, step }))
                        .collect(),
                }],
            }],
            ..LocalGraph::default()
        },
        LocalGraph {
            vertices: 7,
            ports: vec![0, 2, 1, 5, 4, 3],
            edges: vec![(0, 1, 0), (2, 5, 1), (5, 4, 2)],
            weights: vec![(1, KIND_SWITCH, 0, 1), (6, KIND_SWITCH, 1, 2)],
            ..LocalGraph::default()
        },
    ]
}

#[test]
fn interleaved_child_columns_keep_the_ordered_boundary_and_addressed_seams() {
    let graphs = interleaved_open_boundary();
    let expected = Engine::over_rows().summarize(&graphs, 0, &[]);
    assert_eq!(
        (expected.classes.clone(), expected.closed_by_counts.clone()),
        flat_component_signature(&graphs)
    );
    assert_eq!(expected.classes[0].ports, [0, 1]);
    assert_eq!(expected.closed_counts[&(KIND_SWITCH, 1)], 8);

    let failure = [Addr {
        path: vec![(0, 0)],
        target: Target::Edge(0),
    }];
    let cut = Engine::over_rows().summarize(&graphs, 0, &failure);
    assert_eq!(cut.classes[0].ports, [0]);
    assert_eq!(
        Engine::for_reachability().summarize(&graphs, 0, &failure),
        cut
    );

    let mut engine = Engine::for_reachability();
    assert_eq!(engine.summarize(&graphs, 0, &[]), expected);
    assert_eq!(
        engine.walked, 0,
        "the interleaved boundary was listed by child cell"
    );
}

#[test]
fn interleaved_blocks_must_fill_disjoint_physical_bands() {
    let mut graphs = interleaved_open_boundary();
    let expected = Engine::over_rows().summarize(&graphs, 0, &[]);
    // Preserve the terminal/wire pairs while placing each four-port stripe
    // in multiple blocks in the logical export order.
    let order = [2, 0, 3, 1, 4, 5];
    let run = &mut graphs[0].children[0].runs[0];
    run.wires = order.iter().map(|&i| run.wires[i]).collect();
    graphs[1].ports = order.iter().map(|&i| graphs[1].ports[i]).collect();
    let mut engine = Engine::for_reachability();
    assert_eq!(engine.summarize(&graphs, 0, &[]), expected);
    assert_eq!(engine.walked, 0);

    let mut overlap = graphs.clone();
    for index in [1, 3] {
        overlap[0].children[0].runs[0].wires[index]
            .as_mut()
            .unwrap()
            .base -= 2;
    }
    let mut open = graphs;
    open[0].children[0].runs[0].wires[0] = None;
    for graphs in [overlap, open] {
        let oracle = Engine::over_rows().summarize(&graphs, 0, &[]);
        assert_eq!(
            (oracle.classes.clone(), oracle.closed_by_counts.clone()),
            flat_component_signature(&graphs)
        );
        assert_ne!(oracle, expected);
        let mut engine = Engine::for_reachability();
        assert_eq!(engine.summarize(&graphs, 0, &[]), oracle);
        assert_eq!(engine.walked, 4);
    }
}

#[test]
fn a_fully_wired_unweighted_join_keeps_even_and_odd_classes_per_copy() {
    let mut graphs = vec![
        LocalGraph {
            vertices: 27,
            ports: vec![15, 8, 10, 11, 9, 25, 12, 14],
            edges: vec![(15, 24, 0), (1, 12, 1)],
            weights: vec![
                (8, KIND_ENDPOINT, 0, 1),
                (10, KIND_ENDPOINT, 0, 1),
                (9, KIND_ENDPOINT, 1, 1),
                (11, KIND_ENDPOINT, 1, 1),
            ],
            children: vec![consecutive_ports(4, 6, 1)],
            ..LocalGraph::default()
        },
        LocalGraph {
            vertices: 6,
            ports: vec![0, 1, 2, 3],
            edges: vec![(0, 4, 0), (4, 2, 1), (1, 3, 2)],
            ..LocalGraph::default()
        },
    ];
    let expected = Engine::over_rows().summarize(&graphs, 0, &[]);
    assert_eq!(
        (expected.classes.clone(), expected.closed_by_counts.clone()),
        flat_component_signature(&graphs)
    );
    assert_eq!(expected.classes[1].ports, [1, 2]);
    assert_eq!(expected.classes[2].ports, [3, 4]);
    assert_eq!(expected.classes[1].counts[&(KIND_ENDPOINT, 0)], 2);

    let cut = [Addr {
        path: vec![(0, 2)],
        target: Target::Edge(1),
    }];
    let cut_oracle = Engine::over_rows().summarize(&graphs, 0, &cut);
    assert_eq!(cut_oracle.classes[1].ports, [1]);
    assert_eq!(
        Engine::for_reachability().summarize(&graphs, 0, &cut),
        cut_oracle
    );

    let mut engine = Engine::for_reachability();
    assert_eq!(engine.summarize(&graphs, 0, &[]), expected);
    assert_eq!(engine.walked, 0, "the joining component was listed by cell");

    let run = &mut graphs[0].children[0].runs[0];
    run.wires.swap(2, 3);
    let crossed = Engine::over_rows().summarize(&graphs, 0, &[]);
    assert_eq!(
        (crossed.classes.clone(), crossed.closed_by_counts.clone()),
        flat_component_signature(&graphs)
    );
    assert_eq!(crossed.classes[1].ports, [1, 3]);
    assert_ne!(expected.classes, crossed.classes);
    let mut fallback = Engine::for_reachability();
    assert_eq!(fallback.summarize(&graphs, 0, &[]), crossed);
    assert_eq!(fallback.walked, 6);
}

#[test]
fn intact_articulation_summaries_fold_the_weights_of_moving_ports() {
    let mut graphs = singleton_attachment_fixture();
    graphs[1]
        .weights
        .extend([(0, KIND_ENDPOINT, 0, 1), (2, KIND_ENDPOINT, 3, 2)]);
    let verify = |graphs: &[LocalGraph]| {
        let oracle = Engine::over_rows().summarize(graphs, 0, &[]);
        assert_eq!(oracle.closed_by_counts, flat_closed_signature(graphs));
        let mut engine = Engine::for_articulation();
        assert_eq!(engine.summarize(graphs, 0, &[]), oracle);
        engine.walked
    };
    assert_eq!(verify(&graphs), 0, "one moving wire per class");
    graphs[1].edges.push((0, 1, 0));
    assert!(
        verify(&graphs) > 0,
        "two wired ports can join parent components"
    );
}
