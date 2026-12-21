use super::*;

#[test]
fn rotated_outside_contexts_keep_every_port_and_member() {
    for case in ["rotated", "crossed", "unequal", "marked"] {
        let mut parent = LocalGraph {
            vertices: 12,
            edges: (0..4)
                .flat_map(|cell| {
                    [
                        (cell, 8 + cell, 2 * cell),
                        (4 + cell, 8 + (cell + 2) % 4, 2 * cell + 1),
                    ]
                })
                .collect(),
            weights: (0..12).map(|v| (v, KIND_SWITCH, 0, 1)).collect(),
            children: vec![Placement {
                term: 1,
                cells: 24,
                runs: vec![WireRun {
                    start: 20,
                    len: 4,
                    wires: [0, 4].map(|base| Some(Wire { base, step: 1 })).to_vec(),
                }],
            }],
            ..Default::default()
        };
        if case == "crossed" {
            parent.edges[1].1 = 8;
            parent.edges[5].1 = 10;
        }
        if case == "unequal" {
            parent.weights[8].3 = 2;
        }
        let terms = [
            parent,
            LocalGraph {
                vertices: 2,
                edges: vec![(0, 1, 0)],
                ports: vec![0, 1],
                weights: vec![(0, KIND_ENDPOINT, 7, 2)],
                ..Default::default()
            },
        ];
        let mut explicit = Engine {
            no_runs: true,
            ..Engine::default()
        };
        let vertices: &[_] = if case == "marked" { &[0] } else { &[] };
        let oracle = explicit.contexts_observing(&terms, 0, 0, 0, &[], vertices);
        let mut folded = Engine::default();
        let answer = folded.run_contexts(&terms, 0, 0, 0, &[], vertices);
        assert_eq!(
            matches!(answer, RunContexts::Shared { .. }),
            case == "rotated",
            "{case}"
        );
        let actual = answer.into_listed();
        assert_eq!(actual.counts, oracle.counts, "{case}");
        assert_eq!(actual.groups.len(), oracle.groups.len(), "{case}");
        for (actual, expected) in actual.groups.iter().zip(&oracle.groups) {
            assert_eq!(actual.cells, expected.cells, "{case}");
            assert_eq!(actual.signature, expected.signature, "{case}");
        }
        if case == "rotated" {
            let member = Counts::from([((KIND_SWITCH, 0), 6), ((KIND_ENDPOINT, 7), 2)]);
            assert_eq!(actual.counts.values().next().unwrap(), &vec![member]);
            assert_eq!(folded.walked, 1);
        } else {
            assert!(
                actual
                    .counts
                    .values()
                    .any(|counts| counts != &actual.counts[&20]),
                "{case}"
            );
            assert_eq!(folded.walked, 8);
        }
    }
}
