//! Tests of the ancestor subgraph (RT-ARCH-814 step 4b.6-1f): L4, on a hand-made graph and on
//! random ones, and the order the flat tie-breaks read.
use super::*;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A random multigraph: vertex keys are a random permutation, wires have random weights (1 to 3,
/// so there are many ties and parallel wires) and a random flat order.
struct Spec {
    keys: Vec<u32>,
    /// (a, b, weight, order)
    wires: Vec<(usize, usize, u64, u32)>,
}

impl Spec {
    fn random(rng: &mut Rng) -> Self {
        let n = 6 + rng.below(10) as usize;
        let mut keys: Vec<u32> = (0..n as u32).collect();
        for i in (1..n).rev() {
            keys.swap(i, rng.below(i as u64 + 1) as usize);
        }
        let m = n + rng.below(2 * n as u64) as usize;
        let mut orders: Vec<u32> = (0..(m + n) as u32).collect();
        for i in (1..orders.len()).rev() {
            orders.swap(i, rng.below(i as u64 + 1) as usize);
        }
        let mut wires = Vec::new();
        // A spanning chain keeps most pairs connected; the rest is random.
        for v in 1..n {
            let u = rng.below(v as u64) as usize;
            wires.push((u, v, 1 + rng.below(3), orders.pop().unwrap()));
        }
        for _ in 0..m - (n - 1) {
            let a = rng.below(n as u64) as usize;
            let b = rng.below(n as u64) as usize;
            if a != b {
                wires.push((a, b, 1 + rng.below(3), orders.pop().unwrap()));
            }
        }
        Self { keys, wires }
    }

    /// The ancestor graph of the vertices `keep` (all of them when `None`), listed in the order
    /// `shuffle` says: the insertion order must not matter.
    fn build(&self, keep: Option<&[bool]>, rng: &mut Rng) -> Mini {
        let n = self.keys.len();
        let mut listed: Vec<usize> = (0..n).filter(|&v| keep.is_none_or(|k| k[v])).collect();
        for i in (1..listed.len()).rev() {
            listed.swap(i, rng.below(i as u64 + 1) as usize);
        }
        let at = |v: usize| listed.iter().position(|&x| x == v);
        let vertices = listed
            .iter()
            .map(|&v| (self.keys[v], format!("v{v}"), "spec".to_owned()))
            .collect();
        let wires = self
            .wires
            .iter()
            .filter_map(|&(a, b, w, order)| {
                Some(Wire {
                    a: at(a)?,
                    b: at(b)?,
                    order,
                    figure: Arc::new(Figure {
                        lower: w,
                        ..Default::default()
                    }),
                    kind: WireKind::Cable {
                        // The cable's path is the tie key of the edge (RT-ARCH-1007): one name
                        // per wire, in natural order (`w2` before `w10`).
                        instances: vec![format!("w{order}")],
                    },
                })
            })
            .collect();
        Ancestors { vertices, wires }.build()
    }

    /// Distances from `from` by weight and by hops, by relaxation to a fixed point.
    fn distances(&self, from: usize) -> (Vec<u64>, Vec<u64>) {
        let n = self.keys.len();
        let (mut by_weight, mut by_hops) = (vec![u64::MAX; n], vec![u64::MAX; n]);
        by_weight[from] = 0;
        by_hops[from] = 0;
        loop {
            let mut changed = false;
            for &(a, b, w, _) in &self.wires {
                for (p, q) in [(a, b), (b, a)] {
                    if by_weight[p] != u64::MAX && by_weight[p] + w < by_weight[q] {
                        by_weight[q] = by_weight[p] + w;
                        changed = true;
                    }
                    if by_hops[p] != u64::MAX && by_hops[p] + 1 < by_hops[q] {
                        by_hops[q] = by_hops[p] + 1;
                        changed = true;
                    }
                }
            }
            if !changed {
                return (by_weight, by_hops);
            }
        }
    }
}

fn names(mini: &Mini, path: &[u32]) -> Vec<String> {
    mini.names(path).into_iter().map(str::to_owned).collect()
}

/// L4 on 1,200 random graphs: the paths of the whole graph are the paths of the subgraph of the
/// vertices on shortest paths (and of that subgraph with other vertices added), vertex ids and
/// adjacency orders kept, however the builder lists the vertices.
#[test]
fn l4_the_ancestor_subgraph_gives_the_paths_of_the_whole_graph() {
    let mut rng = Rng(0x4c34);
    let (mut graphs, mut ties, mut compared) = (0, 0, 0);
    while graphs < 1_200 {
        let spec = Spec::random(&mut rng);
        let n = spec.keys.len();
        let (x, y) = (rng.below(n as u64) as usize, rng.below(n as u64) as usize);
        if x == y {
            continue;
        }
        let (wx, hx) = spec.distances(x);
        let (wy, hy) = spec.distances(y);
        if wx[y] == u64::MAX {
            continue;
        }
        graphs += 1;
        let whole = spec.build(None, &mut rng);
        let (from, to) = (format!("v{x}"), format!("v{y}"));
        let fastest = names(&whole, &whole.fastest(&from, &to).unwrap());
        let (least, most) = whole.hop_extremes(&from, &to).unwrap();
        let (least, most) = (names(&whole, &least), names(&whole, &most));
        let on_weight: Vec<bool> = (0..n).map(|v| wx[v] + wy[v] == wx[y]).collect();
        let on_hops: Vec<bool> = (0..n).map(|v| hx[v] + hy[v] == hx[y]).collect();
        // The vertices of other shortest paths make the graph a tie.
        ties += usize::from(on_weight.iter().filter(|&&on| on).count() > fastest.len());
        for superset in [false, true] {
            let widen = |on: &[bool], rng: &mut Rng| -> Vec<bool> {
                on.iter()
                    .map(|&v| v || (superset && rng.below(3) == 0))
                    .collect()
            };
            let keep = widen(&on_weight, &mut rng);
            let sub = spec.build(Some(&keep), &mut rng);
            assert_eq!(
                names(&sub, &sub.fastest(&from, &to).unwrap()),
                fastest,
                "fastest (superset {superset}) of {} wires",
                spec.wires.len()
            );
            let keep = widen(&on_hops, &mut rng);
            let sub = spec.build(Some(&keep), &mut rng);
            let (sub_least, sub_most) = sub.hop_extremes(&from, &to).unwrap();
            assert_eq!(
                names(&sub, &sub_least),
                least,
                "least (superset {superset})"
            );
            assert_eq!(names(&sub, &sub_most), most, "most (superset {superset})");
            compared += 3;
        }
    }
    assert!(ties > 100, "the graphs have ties: {ties}");
    assert_eq!(compared, 7_200);
}

/// A vertex outside `S` with a smaller id than a vertex of `S` changes nothing: `x` reaches `y`
/// through `a` or `b` at the same cost; `c`, a dead end with the smallest key, hangs off `x`.
#[test]
fn l4_a_vertex_outside_s_with_a_smaller_id_changes_nothing() {
    let spec = Spec {
        // c (key 0), x (3), a (2), b (1), y (4): b is smaller than a, c smaller than all.
        keys: vec![0, 3, 2, 1, 4],
        wires: vec![
            (1, 0, 1, 0), // x - c
            (1, 2, 1, 1), // x - a
            (1, 3, 1, 2), // x - b
            (2, 4, 1, 3), // a - y
            (3, 4, 1, 4), // b - y
        ],
    };
    let mut rng = Rng(1);
    let whole = spec.build(None, &mut rng);
    let path = names(&whole, &whole.fastest("v1", "v4").unwrap());
    // The two paths tie on weight and hops; the first differing edge decides: x-a is cable w1 and
    // x-b is cable w2 (RT-ARCH-1007: the tie reads the cable's path, not the vertex keys).
    assert_eq!(path, ["v1", "v2", "v4"]);
    let in_s = [false, true, true, true, true];
    let sub = spec.build(Some(&in_s), &mut rng);
    assert_eq!(names(&sub, &sub.fastest("v1", "v4").unwrap()), path);
}

/// Two equal-latency paths: the tie-break takes the path whose first differing edge has the lesser
/// cable path (RT-ARCH-1007). The ancestor graph takes it from the cable names, not from the vertex
/// keys nor from the order the builder lists the vertices in, and it moves when the names move.
#[test]
fn the_tie_break_reads_the_flat_key_not_the_order_vertices_are_listed_in() {
    let wires = |first: u32, second: u32| -> Vec<(usize, usize, u64, u32)> {
        vec![
            (0, 1, 2, first),
            (0, 2, 2, second),
            (1, 3, 2, 2),
            (2, 3, 2, 3),
        ]
    };
    // x = v0, hubs v1 and v2, y = v3.
    let low_first = Spec {
        keys: vec![0, 1, 2, 3],
        wires: wires(0, 1),
    };
    // The vertex keys swapped changes nothing; the cable names swapped moves the path.
    let swapped_keys = Spec {
        keys: vec![0, 2, 1, 3],
        wires: wires(0, 1),
    };
    let swapped_names = Spec {
        keys: vec![0, 1, 2, 3],
        wires: wires(1, 0),
    };
    for seed in 0..20 {
        let mut rng = Rng(seed);
        let mini = low_first.build(None, &mut rng);
        assert_eq!(
            names(&mini, &mini.fastest("v0", "v3").unwrap()),
            ["v0", "v1", "v3"],
            "listed in order {seed}"
        );
        let mini = swapped_keys.build(None, &mut rng);
        assert_eq!(
            names(&mini, &mini.fastest("v0", "v3").unwrap()),
            ["v0", "v1", "v3"],
            "vertex keys swapped, listed in order {seed}"
        );
        let mini = swapped_names.build(None, &mut rng);
        assert_eq!(
            names(&mini, &mini.fastest("v0", "v3").unwrap()),
            ["v0", "v2", "v3"],
            "cable names swapped, listed in order {seed}"
        );
    }
}

/// A wire with no cable instance keys on the pin it enters (RT-ARCH-1007), never on a vertex
/// index: two parallel cable-less wires into different pins do not tie, whatever the vertex keys
/// and the order the builder lists them in say.
#[test]
fn cable_less_wires_into_different_pins_do_not_tie() {
    for seed in 0..20 {
        for keys in [[0u32, 1, 2, 3], [0, 2, 1, 3]] {
            let mut rng = Rng(seed);
            let mut listed: Vec<usize> = vec![0, 1, 2, 3];
            for i in (1..listed.len()).rev() {
                listed.swap(i, rng.below(i as u64 + 1) as usize);
            }
            let at = |v: usize| listed.iter().position(|&x| x == v).unwrap();
            let vertices = listed
                .iter()
                .map(|&v| (keys[v], format!("p{v}"), "spec".to_owned()))
                .collect();
            let wire = |a: usize, b: usize, order: u32| Wire {
                a: at(a),
                b: at(b),
                order,
                figure: Arc::new(Figure {
                    lower: 2,
                    ..Default::default()
                }),
                kind: WireKind::Cable {
                    instances: Vec::new(),
                },
            };
            // x = p0; two parallel routes p0-p1-p3 and p0-p2-p3, listed with the heavier key first.
            let wires = vec![wire(0, 2, 0), wire(0, 1, 1), wire(2, 3, 2), wire(1, 3, 3)];
            let mini = Ancestors { vertices, wires }.build();
            assert_eq!(
                names(&mini, &mini.fastest("p0", "p3").unwrap()),
                ["p0", "p1", "p3"],
                "seed {seed}, keys {keys:?}: the route entering p1 first is the lesser"
            );
        }
    }
}

/// Local cable labels come from the oriented edge, including when that orientation is reversed.
#[test]
fn local_connection_names_follow_reversed_edge_orientation() {
    let vertices = vec![
        (0u32, "p0".to_owned(), "spec".to_owned()),
        (1u32, "p1".to_owned(), "spec".to_owned()),
        (2u32, "hub".to_owned(), "spec".to_owned()),
    ];
    let forwarding = Wire {
        a: 0,
        b: 2,
        order: 0,
        figure: Arc::new(Figure::default()),
        kind: WireKind::Forwarding,
    };
    let cable = Wire {
        a: 1,
        b: 0,
        order: 1,
        figure: Arc::new(Figure::default()),
        kind: WireKind::Cable {
            instances: Vec::new(),
        },
    };
    let mini = Ancestors {
        vertices,
        wires: vec![forwarding, cable],
    }
    .build();

    let edge = mini
        .graph
        .kinds
        .iter()
        .position(|kind| matches!(kind, EdgeKind::Cable(0)))
        .expect("the local connection has a graph edge");
    let describe = mini.describe();
    let names = describe.connection_names(edge, 0);
    assert_eq!(names, ("p1", "p0"));
}
