//! The grouped hop bound against `exact_terminal_path_bound` on random graphs, and the unit tests
//! of the tie-break (L2), the certificate and the exceptions.
use super::*;
use fabric_analysis::reachability::{
    exact_terminal_path_bound, ExactTerminalPathBound as Flat, TerminalGraph,
};

struct Lcg(u64);

impl Lcg {
    fn next(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) % bound
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next(100) < percent
    }

    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.next(i as u64 + 1) as usize;
            v.swap(i, j);
        }
    }
}

struct Adj(Vec<Vec<u32>>);

impl TerminalGraph for Adj {
    fn vertex_count(&self) -> u64 {
        self.0.len() as u64
    }

    fn for_each_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32)) {
        for n in &self.0[vertex as usize] {
            visit(*n);
        }
    }
}

/// A graph as the flat function sees it and as the model states it.
struct Case {
    graph: Adj,
    terminals: Vec<u32>,
    model: HopModel,
}

struct Class {
    lo: u32,
    hi: u32,
    hops: u32,
    lanes: u32,
}

/// Random hubs, classes and groups; `mode` 0 is a random graph, 1 two tiers, 2 three tiers.
fn random_case(rng: &mut Lcg, mode: u64) -> Case {
    let (hubs, mut specs): (usize, Vec<Class>) = match mode {
        0 => {
            let n = 2 + rng.next(9) as usize;
            let mut v = Vec::new();
            for a in 0..n {
                for b in a..n {
                    if (a != b || rng.chance(5)) && rng.chance(30) {
                        v.push((a, b));
                    }
                }
            }
            (
                n,
                v.into_iter()
                    .map(|(a, b)| (a as u32, b as u32))
                    .map(|(lo, hi)| Class {
                        lo,
                        hi,
                        hops: 0,
                        lanes: 0,
                    })
                    .collect(),
            )
        }
        1 => {
            let leaves = 2 + rng.next(6) as usize;
            let spines = 1 + rng.next(5) as usize;
            let mut v = Vec::new();
            for l in 0..leaves {
                for s in 0..spines {
                    if rng.chance(70) {
                        v.push(Class {
                            lo: l as u32,
                            hi: (leaves + s) as u32,
                            hops: 0,
                            lanes: 0,
                        });
                    }
                }
            }
            (leaves + spines, v)
        }
        _ => {
            let leaves = 2 + rng.next(5) as usize;
            let spines = 2 + rng.next(4) as usize;
            let cores = 1 + rng.next(3) as usize;
            let mut v = Vec::new();
            for l in 0..leaves {
                for s in 0..spines {
                    if rng.chance(55) {
                        v.push(Class {
                            lo: l as u32,
                            hi: (leaves + s) as u32,
                            hops: 0,
                            lanes: 0,
                        });
                    }
                }
            }
            for s in 0..spines {
                for c in 0..cores {
                    if rng.chance(60) {
                        v.push(Class {
                            lo: (leaves + s) as u32,
                            hi: (leaves + spines + c) as u32,
                            hops: 0,
                            lanes: 0,
                        });
                    }
                }
            }
            (leaves + spines + cores, v)
        }
    };
    // Parallel classes of other lengths between some pairs.
    let mut more = Vec::new();
    for s in specs.iter_mut() {
        s.hops = 1 + rng.next(3) as u32;
        s.lanes = 1 + rng.next(3) as u32;
        if rng.chance(15) {
            more.push(Class {
                lo: s.lo,
                hi: s.hi,
                hops: 1 + rng.next(3) as u32,
                lanes: 1 + rng.next(2) as u32,
            });
        }
    }
    // A class is a pair and a length: drop duplicates.
    specs.extend(more);
    specs.sort_by_key(|c| (c.lo, c.hi, c.hops));
    specs.dedup_by_key(|c| (c.lo, c.hi, c.hops));
    // Groups: anchors are the leaves of a tiered graph, any hub in a random one.
    let anchor_pool = match mode {
        0 => hubs,
        _ => hubs.min(2 + rng.next(4) as usize),
    };
    let groups = 1 + rng.next(6) as usize;
    let mut group_spec: Vec<(u32, u32, usize)> = Vec::new();
    for _ in 0..groups {
        group_spec.push((
            rng.next(anchor_pool as u64) as u32,
            1 + rng.next(3) as u32,
            1 + rng.next(4) as usize,
        ));
    }
    // Two groups with one anchor and one length would merge in a skeleton.
    group_spec.sort();
    group_spec.dedup_by_key(|g| (g.0, g.1));

    // The vertices: hubs, the interior of each lane, the interior and the end of each terminal
    // chain. Ids are a random permutation, so the order of ids is not the order of anything.
    let mut count = hubs;
    let mut lane_interiors: Vec<Vec<Vec<u32>>> = Vec::new();
    for s in &specs {
        let mut lanes = Vec::new();
        for _ in 0..s.lanes {
            let mut ids = Vec::new();
            for _ in 1..s.hops {
                ids.push(count as u32);
                count += 1;
            }
            lanes.push(ids);
        }
        lane_interiors.push(lanes);
    }
    let mut term_vertices: Vec<Vec<Vec<u32>>> = Vec::new();
    for g in &group_spec {
        let mut members = Vec::new();
        for _ in 0..g.2 {
            // From the anchor to the terminal: `hops - 1` interior vertices, then the terminal.
            let mut chain = Vec::new();
            for _ in 0..g.1 {
                chain.push(count as u32);
                count += 1;
            }
            members.push(chain);
        }
        term_vertices.push(members);
    }
    let mut perm: Vec<u32> = (0..count as u32).collect();
    rng.shuffle(&mut perm);
    let id = |v: u32| perm[v as usize];
    let mut adj = vec![Vec::new(); count];
    let edge = |a: u32, b: u32, adj: &mut Vec<Vec<u32>>| {
        adj[id(a) as usize].push(id(b));
        adj[id(b) as usize].push(id(a));
    };
    let mut model_classes = Vec::new();
    for (s, lanes) in specs.iter().zip(&lane_interiors) {
        let mut near = (u64::MAX, u64::MAX);
        for ids in lanes {
            let mut chain = vec![s.lo];
            chain.extend(ids);
            chain.push(s.hi);
            for w in chain.windows(2) {
                edge(w[0], w[1], &mut adj);
            }
            if s.hops >= 2 {
                near.0 = near.0.min(u64::from(id(ids[0])));
                near.1 = near.1.min(u64::from(id(*ids.last().unwrap())));
            }
        }
        model_classes.push(ModelClass {
            lo: s.lo,
            hi: s.hi,
            hops: s.hops,
            near: if s.hops >= 2 { near } else { (0, 0) },
        });
    }
    // Terminals: positions are a random permutation over the members.
    let total: usize = group_spec.iter().map(|g| g.2).sum();
    let mut positions: Vec<u64> = (0..total as u64).collect();
    rng.shuffle(&mut positions);
    let mut terminals = vec![0u32; total];
    let mut model_groups = Vec::new();
    let mut taken = 0usize;
    for (g, members) in group_spec.iter().zip(&term_vertices) {
        let mut own: Vec<u64> = positions[taken..taken + g.2].to_vec();
        taken += g.2;
        for (chain, pos) in members.iter().zip(&own) {
            let mut at = g.0;
            for v in chain {
                edge(at, *v, &mut adj);
                at = *v;
            }
            terminals[*pos as usize] = id(at);
        }
        own.sort_unstable();
        let mut intervals: Vec<(u64, u64)> = Vec::new();
        for p in &own {
            match intervals.last_mut() {
                Some(last) if *p == last.1 + 1 => last.1 = *p,
                _ => intervals.push((*p, *p)),
            }
        }
        model_groups.push(ModelGroup {
            anchor: g.0,
            hops: g.1,
            intervals,
            count: g.2 as u64,
        });
    }
    let model = HopModel {
        hubs,
        hub_key: (0..hubs as u32).map(|h| u64::from(id(h))).collect(),
        classes: model_classes,
        groups: model_groups,
    };
    model.validate().expect("a valid model");
    Case {
        graph: Adj(adj),
        terminals,
        model,
    }
}

/// The flat outcome with vertices turned into positions.
fn flat_outcome(case: &Case, max: u32) -> HopOutcome {
    let pos = |v: u32| {
        case.terminals
            .iter()
            .position(|t| *t == v)
            .expect("an endpoint is a terminal") as u64
    };
    match exact_terminal_path_bound(&case.graph, &case.terminals, max) {
        Flat::Empty => HopOutcome::Empty,
        Flat::Within {
            diameter,
            endpoints,
        } => HopOutcome::Within {
            diameter,
            endpoints: (pos(endpoints.0), pos(endpoints.1)),
        },
        Flat::WithinBound {
            observed_lower_bound,
            certified_upper_bound,
            endpoints,
        } => HopOutcome::WithinBound {
            observed_lower_bound,
            certified_upper_bound,
            endpoints: (pos(endpoints.0), pos(endpoints.1)),
        },
        Flat::Exceeded {
            distance,
            endpoints,
        } => HopOutcome::Exceeded {
            distance,
            endpoints: (pos(endpoints.0), pos(endpoints.1)),
        },
        Flat::Unreachable { endpoints } => HopOutcome::Unreachable {
            endpoints: (pos(endpoints.0), pos(endpoints.1)),
        },
        Flat::InvalidTerminal { .. } => unreachable!(),
    }
}

/// The largest finite hop distance between two terminals, by breadth-first search from each.
fn diameter(case: &Case) -> u32 {
    let mut best = 0;
    for &t in &case.terminals {
        let mut dist = vec![u32::MAX; case.graph.0.len()];
        dist[t as usize] = 0;
        let mut queue = std::collections::VecDeque::from([t]);
        while let Some(v) = queue.pop_front() {
            for &n in &case.graph.0[v as usize] {
                if dist[n as usize] == u32::MAX {
                    dist[n as usize] = dist[v as usize] + 1;
                    queue.push_back(n);
                }
            }
        }
        for &u in &case.terminals {
            if dist[u as usize] != u32::MAX {
                best = best.max(dist[u as usize]);
            }
        }
    }
    best
}

#[derive(Default, Debug)]
struct Coverage {
    graphs: usize,
    comparisons: usize,
    within: usize,
    within_bound: usize,
    exceeded: usize,
    unreachable: usize,
    certified: usize,
    midpoints: u64,
    dijkstras: u64,
    pivots: u64,
}

fn run_random(seeds: std::ops::Range<u64>) -> Coverage {
    let mut cov = Coverage::default();
    for seed in seeds {
        let mut rng = Lcg(seed * 7919 + 13);
        let case = random_case(&mut rng, seed % 3);
        cov.graphs += 1;
        let d = diameter(&case);
        let mut caps = vec![0, 1, 2, 3, d.saturating_sub(1), d, d + 1, d + 2, 1000];
        caps.sort_unstable();
        caps.dedup();
        for max in caps {
            let flat = flat_outcome(&case, max);
            let (mine, stats) = exact(&case.model, max);
            assert_eq!(
                mine, flat,
                "seed {seed} max {max}: the grouped run and the flat function differ\n{:#?}",
                case.model
            );
            cov.comparisons += 1;
            cov.midpoints += stats.midpoints;
            cov.dijkstras += stats.dijkstras;
            cov.pivots += stats.pivots;
            match flat {
                HopOutcome::Within { .. } => cov.within += 1,
                HopOutcome::WithinBound { .. } => cov.within_bound += 1,
                HopOutcome::Exceeded { .. } => cov.exceeded += 1,
                HopOutcome::Unreachable { .. } => cov.unreachable += 1,
                HopOutcome::Empty => {}
            }
            if certify(&case.model, max) {
                cov.certified += 1;
                assert!(
                    flat.passes(),
                    "seed {seed} max {max}: certified but the flat function says {flat:?}"
                );
            }
            // The check the build runs agrees on pass and fail, and on the words of a failure.
            let (outcome, _) = check(&case.model, max);
            match outcome {
                None => assert!(flat.passes(), "seed {seed} max {max}"),
                Some(o) => assert_eq!(o, flat, "seed {seed} max {max}"),
            }
        }
    }
    cov
}

#[test]
fn the_grouped_run_equals_the_flat_function_on_random_graphs() {
    let cov = run_random(0..3000);
    eprintln!("hop_bound random: {cov:?}");
    assert!(cov.graphs >= 2000);
    // Every outcome, and the paths that need a midpoint, are exercised.
    assert!(cov.within > 50, "{cov:?}");
    assert!(cov.within_bound > 50, "{cov:?}");
    assert!(cov.exceeded > 200, "{cov:?}");
    assert!(cov.unreachable > 50, "{cov:?}");
    assert!(cov.certified > 20, "{cov:?}");
    assert!(cov.midpoints > 500, "{cov:?}");
}

/// A model by hand: the pivot's group at hub 0, the far group at hub 4, three hubs between them
/// whose vertex ids run 1 > 3 > 2 while the near vertices at hub 4 run the other way for one
/// pair of them.
fn three_candidates(near_at_4: [u64; 3], hub_ids: [u64; 3]) -> HopModel {
    let mut classes = Vec::new();
    for (i, mid) in [1u32, 2, 3].into_iter().enumerate() {
        classes.push(ModelClass {
            lo: 0,
            hi: mid,
            hops: 3,
            near: (100 + i as u64, 200 + i as u64),
        });
        classes.push(ModelClass {
            lo: mid,
            hi: 4,
            hops: 3,
            near: (300 + i as u64, near_at_4[i]),
        });
    }
    HopModel {
        hubs: 5,
        hub_key: vec![0, hub_ids[0], hub_ids[1], hub_ids[2], 4],
        classes,
        groups: vec![
            ModelGroup {
                anchor: 0,
                hops: 2,
                intervals: vec![(0, 0)],
                count: 1,
            },
            ModelGroup {
                anchor: 4,
                hops: 2,
                intervals: vec![(1, 1)],
                count: 1,
            },
        ],
    }
}

/// L2: at a hub with three candidates one hop closer, the midpoint walk takes the class whose
/// near vertex has the smallest id, whatever the ids of the hubs it leads to.
#[test]
fn the_midpoint_takes_the_smallest_near_vertex_not_the_smallest_hub() {
    // The path is 2 + 3 + 3 + 2 = 10 hops, the midpoint 5 from the far end: the hub one chain in.
    for (near, ids, want) in [
        ([5, 7, 6], [30, 10, 20], 1u32),
        ([7, 5, 6], [10, 30, 20], 2),
        ([7, 6, 5], [10, 20, 30], 3),
    ] {
        let model = three_candidates(near, ids);
        model.validate().unwrap();
        let mut run = Exact::new(&model, 10);
        let hp = run.hub_dist(0);
        assert_eq!(hp[4], 6);
        let mid = run.midpoint((0, 0), (1, 1), 10, &hp);
        assert_eq!(mid, Source::Hub(want), "near {near:?} hub ids {ids:?}");
    }
}

/// A set of members, a pivot, a far group, and `max` between the diameter and the certificate:
/// the loop picks the next pivot by the largest bound and the smallest position.
#[test]
fn a_two_tier_domain_at_its_diameter_visits_every_terminal_and_the_certificate_skips_it() {
    // Four leaves of three terminals; one spine per pair of leaves, so every pair of leaves shares
    // a spine and no spine reaches the other two leaves in under 11 hops: 2 + 3 + 3 + 2 between
    // leaves that share a spine.
    let leaves = 4u32;
    let pairs: Vec<(u32, u32)> = (0..leaves)
        .flat_map(|a| (a + 1..leaves).map(move |b| (a, b)))
        .collect();
    let spines = pairs.len() as u32;
    let mut classes = Vec::new();
    for (s, (a, b)) in pairs.iter().enumerate() {
        for l in [a, b] {
            classes.push(ModelClass {
                lo: *l,
                hi: leaves + s as u32,
                hops: 3,
                near: (10 * u64::from(*l) + s as u64, 1000 + u64::from(*l)),
            });
        }
    }
    let mut groups = Vec::new();
    for l in 0..leaves {
        groups.push(ModelGroup {
            anchor: l,
            hops: 2,
            intervals: vec![(3 * u64::from(l), 3 * u64::from(l) + 2)],
            count: 3,
        });
    }
    let model = HopModel {
        hubs: (leaves + spines) as usize,
        hub_key: (0..u64::from(leaves + spines)).collect(),
        classes,
        groups,
    };
    model.validate().unwrap();
    assert!(certify(&model, 10));
    assert!(!certify(&model, 9));
    let (outcome, stats) = exact(&model, 10);
    assert!(outcome.passes(), "{outcome:?}");
    // The bound is the diameter: only a pivot has a bound that low, so each of the 12 terminals
    // is one.
    assert_eq!(stats.pivots, 12, "{stats:?}");
    assert_eq!(
        exact(&model, 9).0,
        HopOutcome::Exceeded {
            distance: 10,
            endpoints: (0, 3)
        }
    );
}

#[test]
fn a_domain_with_a_missing_link_is_unreachable_with_the_first_pair() {
    // Two leaves with no spine in common and no path at all.
    let model = HopModel {
        hubs: 3,
        hub_key: vec![0, 1, 2],
        classes: vec![ModelClass {
            lo: 0,
            hi: 2,
            hops: 3,
            near: (5, 6),
        }],
        groups: vec![
            ModelGroup {
                anchor: 0,
                hops: 2,
                intervals: vec![(0, 0), (2, 2)],
                count: 2,
            },
            ModelGroup {
                anchor: 1,
                hops: 2,
                intervals: vec![(1, 1)],
                count: 1,
            },
        ],
    };
    model.validate().unwrap();
    assert_eq!(
        exact(&model, 100).0,
        HopOutcome::Unreachable { endpoints: (0, 1) }
    );
    assert!(!certify(&model, 100));
}

#[test]
fn a_weighted_physical_island_must_cover_the_later_effective_term() {
    use crate::{
        build::placement_runs::{CellRun, Hop},
        term_graph::local_graph::LocalGraphs,
    };
    use fabric_model::normalized::TermKey;
    let mut graph = LocalGraphs::default();
    graph.cell_child = vec![vec![1, 1, 2, 2], vec![3], vec![4], vec![], vec![]];
    let owners = |start, end| {
        [
            Hop {
                parent: TermKey(0),
                run: CellRun { start, end },
            },
            Hop {
                parent: TermKey(1),
                run: CellRun { start: 0, end: 1 },
            },
        ]
    };
    assert!(super::same_effective_island(&graph, &owners(0, 2), 3));
    assert!(super::same_effective_island(&graph, &owners(2, 4), 4));
    // The first requested cell is unchanged. The later effective term cannot
    // inherit a path or verdict obtained in that representative's layout.
    assert!(!super::same_effective_island(&graph, &owners(1, 3), 3));
}
