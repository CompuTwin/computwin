use super::*;

#[test]
fn articulation_shares_physical_presence_but_keeps_the_exact_ordered_partition() {
    for case in ["same", "crossed", "missing", "joining"] {
        let mut parent = LocalGraph {
            vertices: 15,
            edges: (0..4).map(|cell| (4 * cell, 4 * cell + 1, cell)).collect(),
            weights: (0..4)
                .flat_map(|cell| {
                    [
                        (4 * cell, KIND_VERTEX, 0, u64::from(cell + 1)),
                        (4 * cell + 2, KIND_VERTEX, 0, 1),
                    ]
                })
                .collect(),
            children: vec![Placement {
                term: 1,
                cells: 15,
                runs: vec![WireRun {
                    start: 11,
                    len: 4,
                    wires: [0, 1, 2].map(|base| Some(Wire { base, step: 4 })).to_vec(),
                }],
            }],
            ..Default::default()
        };
        if case == "crossed" {
            parent.edges[1] = (5, 6, 1);
        }
        if case == "missing" {
            parent.weights.retain(|&(vertex, _, _, _)| vertex != 6);
        }
        let child = LocalGraph {
            vertices: 3,
            ports: vec![0, 1, 2],
            edges: if case == "joining" {
                vec![(1, 2, 0)]
            } else {
                vec![]
            },
            ..Default::default()
        };
        let terms = [parent, child];
        let explicit = Engine::over_rows().contexts(&terms, 0, 0, 0, &[]);
        let mut engine = Engine::for_articulation();
        let actual = engine.run_contexts(&terms, 0, 0, 0, &[], &[]);
        assert_eq!(
            matches!(actual, RunContexts::Shared { .. }),
            case == "same",
            "{case}"
        );
        let actual = actual.into_listed();
        assert_eq!(actual.groups.len(), explicit.groups.len(), "{case}");
        for (group, expected) in actual.groups.iter().zip(&explicit.groups) {
            assert_eq!(group.signature, expected.signature, "{case}");
            assert_eq!(group.cells, expected.cells, "{case}");
        }
        if case == "same" {
            assert_eq!(engine.walked, 1);
            assert_ne!(explicit.counts[&11], explicit.counts[&14]);
            for counts in actual.counts.values() {
                assert_eq!(counts, &vec![Counts::from([((KIND_VERTEX, 0), 1)]); 2]);
            }
        } else {
            assert_eq!(engine.walked, 8, "{case}");
            assert_eq!(actual.counts, explicit.counts, "{case}");
        }
    }
}
