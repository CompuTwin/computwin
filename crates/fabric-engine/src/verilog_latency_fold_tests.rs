//! The certified fold of the term track (`build::latency_fold`) against the flat anchored tally on
//! synthetic two-tier graphs (RT-ARCH-814 step 4b.6-1e): leaf hubs with terminals behind them and
//! spine hubs between the leaves, each hub-to-hub chain as the lowering emits it (a forwarding
//! edge, the link, a forwarding edge) and each terminal chain as two edges. The same description
//! gives the flat `HopGraph` (the tally's input) and the skeleton component (the fold's).
use super::*;
use crate::build::latency_fold::{fold_component, Folded};
use crate::build::{
    hop_runs::GroupKind,
    skeleton::{Anchor, Component, EdgeClass, Group, Meta, Part},
};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A chain between two hubs: forwarding weight, link weight, forwarding weight, and the steps of
/// the link (names of cable types).
#[derive(Clone)]
struct ChainSpec {
    a: u32,
    b: u32,
    w: [u64; 3],
    steps: Vec<u8>,
    unstated: bool,
}

/// A terminal behind a leaf hub: link weight, forwarding weight, steps.
#[derive(Clone)]
struct TermSpec {
    leaf: u32,
    w: [u64; 2],
    steps: Vec<u8>,
    unstated: bool,
}

#[derive(Clone, Default)]
struct Spec {
    leaves: u32,
    spines: u32,
    chains: Vec<ChainSpec>,
    terms: Vec<TermSpec>,
}

fn step_of(name: u8) -> LatencyStep {
    LatencyStep {
        kind: LatencyStepKind::Cable,
        specification: format!("cable{name}"),
    }
}

fn device() -> LatencyStep {
    LatencyStep {
        kind: LatencyStepKind::Device,
        specification: UNBOUND.to_owned(),
    }
}

/// What a spec builds.
struct Built {
    names: Vec<String>,
    terminals: Vec<u32>,
    component: Component,
    chains: Vec<Meta>,
    graph: HopGraph,
    figures: Figures,
}

fn meta(weight: u64, hops: u32, mark: bool, fwd: Vec<LatencyStep>, rev: Vec<LatencyStep>) -> Meta {
    Meta {
        weight,
        hops,
        mark,
        mode_unproved: false,
        gaps: if mark {
            vec![("gap".to_owned(), "latency".to_owned())]
        } else {
            Vec::new()
        },
        fwd,
        rev,
        end: None,
        internal: false,
    }
}

impl Spec {
    /// The flat graph and the skeleton component. `shuffle` numbers the vertices and orders the
    /// edges at random, and gives the terminals random positions.
    fn build(&self, rng: &mut Rng, shuffle: bool) -> Built {
        let hubs = self.leaves + self.spines;
        // Labels: hubs first, then the vertices of each chain and terminal.
        let mut next = hubs;
        let mut label = || {
            next += 1;
            next - 1
        };
        // (from, to, kind, weight, unstated, steps) over labels.
        type Wire = (u32, u32, EdgeKind, u64, bool, Vec<LatencyStep>);
        let mut wires: Vec<Wire> = Vec::new();
        let mut terminal_labels: Vec<u32> = Vec::new();
        for c in &self.chains {
            let (p1, p2) = (label(), label());
            let steps: Vec<LatencyStep> = c.steps.iter().map(|s| step_of(*s)).collect();
            // The unstated figure sits on a forwarding edge (a link's gap would need the flat
            // connection table the tally names it by).
            wires.push((
                p1,
                c.a,
                EdgeKind::Forwarding,
                c.w[0],
                c.unstated,
                Vec::new(),
            ));
            wires.push((p1, p2, EdgeKind::Cable(0), c.w[1], false, steps));
            wires.push((p2, c.b, EdgeKind::Forwarding, c.w[2], false, Vec::new()));
        }
        for t in &self.terms {
            let (terminal, port) = (label(), label());
            let steps: Vec<LatencyStep> = t.steps.iter().map(|s| step_of(*s)).collect();
            wires.push((terminal, port, EdgeKind::Cable(0), t.w[0], false, steps));
            wires.push((
                port,
                t.leaf,
                EdgeKind::Forwarding,
                t.w[1],
                t.unstated,
                Vec::new(),
            ));
            terminal_labels.push(terminal);
        }
        let total = next;
        let mut perm: Vec<u32> = (0..total).collect();
        if shuffle {
            for i in (1..perm.len()).rev() {
                perm.swap(i, rng.below(i as u64 + 1) as usize);
            }
        }
        let vertex = |l: u32| perm[l as usize];
        let mut order: Vec<usize> = (0..wires.len()).collect();
        if shuffle {
            for i in (1..order.len()).rev() {
                order.swap(i, rng.below(i as u64 + 1) as usize);
            }
        }
        let paths: Vec<String> = (0..total).map(|i| format!("d{i}/p")).collect();
        let edges: Vec<(u32, u32, EdgeKind)> = order
            .iter()
            .map(|&i| (vertex(wires[i].0), vertex(wires[i].1), wires[i].2))
            .collect();
        let mut graph = HopGraph::synthetic(&paths, &edges);
        let mut figures = Figures {
            list: Vec::new(),
            intern: HashMap::new(),
            connection: Vec::new(),
            edge: Vec::new(),
            gap_edges: Vec::new(),
            unstated: Vec::new(),
        };
        for (at, &i) in order.iter().enumerate() {
            let wire = &wires[i];
            figures.list.push(Arc::new(Figure {
                lower: wire.3,
                gaps: if wire.4 {
                    vec![Gap {
                        component: format!("gap{at}"),
                        term: "latency",
                    }]
                } else {
                    Vec::new()
                },
                steps: wire.5.clone(),
                ..Default::default()
            }));
            figures.edge.push(at as u32);
            figures.unstated.push(wire.4);
            if wire.4 {
                figures.gap_edges.push(at as u32);
            }
        }
        graph.set_edge_weights(&figures.lower_bounds());
        graph.set_edge_marks(&figures.unstated_edges());

        // The terminals' positions.
        let mut by_position: Vec<usize> = (0..self.terms.len()).collect();
        if shuffle {
            for i in (1..by_position.len()).rev() {
                by_position.swap(i, rng.below(i as u64 + 1) as usize);
            }
        }
        let terminals: Vec<u32> = by_position
            .iter()
            .map(|&t| vertex(terminal_labels[t]))
            .collect();

        // The component: chain figures, edge classes, groups and parts, anchors.
        let mut chains: Vec<Meta> = Vec::new();
        let bit_of = |m: Meta, key: String, chains: &mut Vec<Meta>| -> usize {
            let _ = &key;
            match chains
                .iter()
                .position(|c| format!("{c:?}") == format!("{m:?}"))
            {
                Some(at) => at,
                None => {
                    chains.push(m);
                    chains.len() - 1
                }
            }
        };
        let mut classes: std::collections::BTreeMap<(u32, u32, u32, bool), (u64, u64, u64, u64)> =
            Default::default();
        for c in &self.chains {
            let (lo, hi, steps) = if c.a <= c.b {
                (c.a, c.b, c.steps.clone())
            } else {
                (c.b, c.a, c.steps.iter().rev().copied().collect())
            };
            let weight = c.w[0] + c.w[1] + c.w[2];
            let link: Vec<LatencyStep> = steps.iter().map(|s| step_of(*s)).collect();
            let mut fwd = link.clone();
            fwd.push(device());
            let mut rev: Vec<LatencyStep> = link.iter().rev().cloned().collect();
            rev.push(device());
            let m = meta(weight, 3, c.unstated, fwd, rev);
            let bit = bit_of(m, String::new(), &mut chains);
            let entry = classes
                .entry((lo, hi, 3, c.unstated))
                .or_insert((u64::MAX, 0, 0, 0));
            entry.0 = entry.0.min(weight);
            entry.1 = entry.1.max(weight);
            entry.2 += 1;
            entry.3 |= 1 << bit;
        }
        let rows = classes
            .into_iter()
            .map(|((lo, hi, hops, mark), (wmin, wmax, lanes, mask))| {
                (
                    EdgeClass {
                        lo,
                        hi,
                        hops,
                        mark,
                        lanes,
                        wmin,
                        wmax,
                        near: (0, 0),
                    },
                    mask,
                )
            });
        let mut component = Component::from_hub_rows((0..hubs).collect(), rows);
        // Terminals by (leaf, chain figure).
        let mut positions: std::collections::BTreeMap<(u32, u64, bool, usize), Vec<u64>> =
            Default::default();
        for (position, &t) in by_position.iter().enumerate() {
            let term = &self.terms[t];
            let weight = term.w[0] + term.w[1];
            let link: Vec<LatencyStep> = term.steps.iter().map(|s| step_of(*s)).collect();
            let outward: Vec<LatencyStep> = link.iter().rev().cloned().collect();
            let mut inward = link;
            inward.push(device());
            let mut m = meta(weight, 2, term.unstated, outward, inward);
            m.end = Some(LatencyStep {
                kind: LatencyStepKind::End,
                specification: UNBOUND.to_owned(),
            });
            let bit = bit_of(m, String::new(), &mut chains);
            positions
                .entry((term.leaf, weight, term.unstated, bit))
                .or_default()
                .push(position as u64);
        }
        let mut group_at: std::collections::BTreeMap<(u32, u64, bool), u32> = Default::default();
        let intervals_of = |list: &[u64]| -> Vec<(u64, u64)> {
            let mut out: Vec<(u64, u64)> = Vec::new();
            for p in list {
                match out.last_mut() {
                    Some(last) if *p == last.1 + 1 => last.1 = *p,
                    _ => out.push((*p, *p)),
                }
            }
            out
        };
        let mut merged: std::collections::BTreeMap<(u32, u64, bool), Vec<u64>> = Default::default();
        for ((leaf, weight, mark, _), list) in &positions {
            merged
                .entry((*leaf, *weight, *mark))
                .or_default()
                .extend(list.iter().copied());
        }
        for ((leaf, weight, mark), mut list) in merged {
            list.sort_unstable();
            group_at.insert((leaf, weight, mark), component.groups.len() as u32);
            component.groups.push(Group {
                kind: GroupKind::Anchored,
                anchor: leaf,
                hops: 2,
                weight,
                mark,
                near: 0,
                count: list.len() as u64,
                intervals: intervals_of(&list),
            });
        }
        for ((leaf, weight, mark, bit), mut list) in positions {
            list.sort_unstable();
            component.parts.push(Part {
                group: group_at[&(leaf, weight, mark)],
                chain: bit as u32,
                count: list.len() as u64,
                intervals: intervals_of(&list),
            });
        }
        // Anchors: the leaves that have terminals.
        let words = (hubs as usize).div_ceil(64);
        let anchors: std::collections::BTreeSet<u32> = self.terms.iter().map(|t| t.leaf).collect();
        for &a in &anchors {
            let incident: Vec<&EdgeClass> = component
                .edges
                .iter()
                .filter(|e| e.lo == a || e.hi == a)
                .collect();
            let wmin = incident.iter().map(|e| e.wmin).min();
            let hmin = incident.iter().map(|e| e.hops).min();
            let mut anchor = Anchor {
                hub: a,
                wmin,
                hmin,
                weight_tight: vec![0; words],
                hop_tight: vec![0; words],
            };
            for e in incident {
                let other = if e.lo == a { e.hi } else { e.lo } as usize;
                if Some(e.wmin) == wmin {
                    anchor.weight_tight[other / 64] |= 1 << (other % 64);
                }
                if Some(e.hops) == hmin {
                    anchor.hop_tight[other / 64] |= 1 << (other % 64);
                }
            }
            component.anchors.push(anchor.into());
        }
        if self.chains.iter().any(|c| c.unstated) || self.terms.iter().any(|t| t.unstated) {
            component
                .gaps
                .insert(("gap".to_owned(), "latency".to_owned()));
        }
        Built {
            names: paths,
            terminals,
            component,
            chains,
            graph,
            figures,
        }
    }

    /// Whether every hub has at least three distinct neighbours, so the flat tally contracts the
    /// chains as the skeleton does.
    fn valid(&self) -> bool {
        let mut neighbours = vec![0u32; (self.leaves + self.spines) as usize];
        for c in &self.chains {
            neighbours[c.a as usize] += 1;
            neighbours[c.b as usize] += 1;
        }
        for t in &self.terms {
            neighbours[t.leaf as usize] += 1;
        }
        neighbours.iter().all(|n| *n >= 3)
    }
}

/// What the tally says and the fold says of one built spec; panics on a disagreement.
fn compare(built: &Built, budget: u64) -> Option<bool> {
    let components = BoundComponents::new();
    let configurations = BTreeMap::new();
    let inputs = LatencyInputs {
        components: &components,
        configurations: &configurations,
        mode: ConstraintMode::Strict,
    };
    let fabric = fabric_model::FabricDef::default();
    let describe = Describe::flat(&built.graph, &built.figures, &inputs, &fabric);
    let bound = Bound::synthetic("net");
    let tallied = tally(
        &built.graph,
        &built.figures,
        &describe,
        &bound,
        &built.terminals,
        budget,
    );
    let name_of = |position: u64| -> anyhow::Result<String> {
        Ok(built.names[built.terminals[position as usize] as usize].clone())
    };
    let folded = fold_component(
        &built.component,
        &built.chains,
        built.terminals.len() as u64,
        &bound,
        &name_of,
        budget,
        true,
    )
    .expect("the fold does not error");
    let (tally_ok, (fold, _)) = match (&tallied, folded) {
        (Ok(draft), Folded::Certified(t, s, _)) => (draft, (t, s)),
        (_, Folded::NotCertified(_)) => return Some(false),
        (Err(error), Folded::Certified(..)) => {
            panic!("the fold certified a domain the tally refuses: {error}")
        }
    };
    let path = |vertex: u32| built.graph.path(vertex).to_owned();
    assert_eq!(fold.worst_half_ps, tally_ok.worst_half_ps, "worst");
    assert_eq!(
        fold.furthest,
        (path(tally_ok.furthest.0), path(tally_ok.furthest.1)),
        "furthest"
    );
    assert_eq!(fold.classes.len(), tally_ok.classes.len(), "class count");
    for (mine, (key, theirs)) in fold.classes.iter().zip(&tally_ok.classes) {
        assert_eq!(&mine.path, key, "class key");
        assert_eq!(mine.pairs, theirs.pairs, "class pairs");
        assert_eq!(mine.worst_half_ps, theirs.worst_half_ps, "class worst");
        assert_eq!(
            mine.worst_pair,
            (
                path(*theirs.worst_path.first().unwrap()),
                path(*theirs.worst_path.last().unwrap())
            ),
            "class worst pair"
        );
    }
    use crate::verilog_latency::FoldSpread;
    match (&fold.path_spread, &tally_ok.path_spread.figure) {
        (
            FoldSpread::Exact {
                worst_half_ps,
                slow,
                ..
            },
            SpreadFigure::Exact,
        ) => {
            assert_eq!(
                *worst_half_ps, tally_ok.path_spread.worst_half_ps,
                "path spread"
            );
            assert_eq!(
                slow,
                &tally_ok.path_spread.slow.map(|(a, b)| (path(a), path(b))),
                "path spread pair"
            );
        }
        (FoldSpread::NotAssessed(_), SpreadFigure::NotAssessed(_)) => {}
        (FoldSpread::Unknown { slow, .. }, SpreadFigure::Unknown) => {
            assert_eq!(
                slow,
                &tally_ok.path_spread.slow.map(|(a, b)| (path(a), path(b))),
                "path spread marked pair"
            );
        }
        (a, b) => panic!(
            "path spread: {} against {b:?}",
            match a {
                FoldSpread::Exact { .. } => "exact",
                FoldSpread::Unknown { .. } => "unknown",
                FoldSpread::NotAssessed(_) => "not assessed",
            }
        ),
    }
    // A domain that reaches an unstated figure has an unknown pair spread, which the caller
    // writes from the figures it names (`unstated`); the fold's own is not compared.
    if matches!(tally_ok.pair_spread.figure, SpreadFigure::Unknown) {
        return Some(true);
    }
    match &fold.pair_spread {
        FoldSpread::Exact {
            worst_half_ps,
            slow,
            fast,
            crossings,
            groups,
            ..
        } => {
            let theirs = &tally_ok.pair_spread;
            assert_eq!(*worst_half_ps, theirs.worst_half_ps, "pair spread");
            assert_eq!(
                slow,
                &theirs.slow.map(|(a, b)| (path(a), path(b))),
                "pair spread slow"
            );
            assert_eq!(
                fast,
                &theirs.fast.map(|(a, b)| (path(a), path(b))),
                "pair spread fast"
            );
            assert_eq!(*crossings, theirs.crossings, "crossings");
            assert_eq!(groups, &theirs.groups, "groups");
        }
        FoldSpread::NotAssessed(_) | FoldSpread::Unknown { .. } => {
            panic!("the fold never skips or marks the pair spread")
        }
    }
    Some(true)
}

const NO_LIMIT: u64 = u64::MAX;

/// A random two-tier spec: ties from a small set of weights, parallel chains, leaf-to-leaf chains
/// (adjacent anchors), a few unstated figures and zero weights, interleaved terminal positions.
fn random_spec(rng: &mut Rng) -> Spec {
    loop {
        let leaves = 2 + rng.below(4) as u32;
        let spines = 1 + rng.below(4) as u32;
        let mut spec = Spec {
            leaves,
            spines,
            ..Default::default()
        };
        // Half the graphs are tame: most chains share one figure, so ties are everywhere and a
        // common tight spine usually exists; the others are wild (zero weights, many steps).
        let tame = rng.below(2) == 0;
        let weight = |rng: &mut Rng| -> u64 {
            if tame {
                return if rng.below(6) == 0 {
                    1 + rng.below(3)
                } else {
                    2
                };
            }
            match rng.below(40) {
                0 => 0,
                n => 1 + n % 3,
            }
        };
        let steps = |rng: &mut Rng| -> Vec<u8> {
            if tame {
                return if rng.below(12) == 0 { vec![1] } else { vec![0] };
            }
            (0..rng.below(3)).map(|_| rng.below(2) as u8).collect()
        };
        for leaf in 0..leaves {
            for spine in leaves..leaves + spines {
                if rng.below(if tame { 8 } else { 4 }) == 0 {
                    continue;
                }
                for _ in 0..1 + rng.below(2) {
                    spec.chains.push(ChainSpec {
                        a: leaf,
                        b: spine,
                        w: [weight(rng), weight(rng), weight(rng)],
                        steps: steps(rng),
                        unstated: !tame && rng.below(60) == 0,
                    });
                }
            }
            if rng.below(if tame { 40 } else { 6 }) == 0 {
                let other = (leaf + 1) % leaves;
                spec.chains.push(ChainSpec {
                    a: leaf.min(other),
                    b: leaf.max(other),
                    w: [weight(rng), weight(rng), weight(rng)],
                    steps: steps(rng),
                    unstated: false,
                });
            }
            for _ in 0..1 + rng.below(3) {
                spec.terms.push(TermSpec {
                    leaf,
                    w: [weight(rng), weight(rng)],
                    steps: steps(rng),
                    unstated: !tame && rng.below(80) == 0,
                });
            }
        }
        if spec.valid() {
            return spec;
        }
    }
}

/// The fold against the anchored tally on 5,000 random two-tier graphs. A fold that does not
/// certify (zero weights, adjacent anchors, no common tight spine, ambiguous steps, unstated
/// figures) is not compared: the domain is expanded, which is the flat tally itself.
#[test]
fn the_certified_fold_equals_the_tally_on_random_two_tier_graphs() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let (mut certified, mut refused) = (0u32, 0u32);
    for _ in 0..5_000 {
        let spec = random_spec(&mut rng);
        let built = spec.build(&mut rng, true);
        match compare(&built, NO_LIMIT) {
            Some(true) => certified += 1,
            _ => refused += 1,
        }
    }
    eprintln!("latency fold random: {certified} certified, {refused} expanded");
    assert!(certified >= 300, "{certified} certified of 5000");
    assert!(refused >= 300, "{refused} expanded of 5000");
}

/// A graph of two leaves with terminals, `spines` spines joined to both, every weight the same.
fn tied(spines: u32) -> Spec {
    let mut spec = Spec {
        leaves: 2,
        spines,
        ..Default::default()
    };
    for leaf in 0..2 {
        for spine in 2..2 + spines {
            spec.chains.push(ChainSpec {
                a: leaf,
                b: spine,
                w: [2, 3, 2],
                steps: vec![0],
                unstated: false,
            });
        }
        for _ in 0..2 {
            spec.terms.push(TermSpec {
                leaf,
                w: [4, 2],
                steps: vec![1],
                unstated: false,
            });
        }
    }
    spec
}

#[test]
fn shared_latency_walks_keep_the_flat_witness_and_split_a_changed_chain() {
    let mut spec = tied(3);
    let mut rng = Rng(137);
    for changed in [false, true] {
        if changed {
            spec.terms[0].steps = vec![2];
        }
        let built = spec.build(&mut rng, true);
        assert_eq!(compare(&built, NO_LIMIT), Some(true));
        let Folded::Certified(_, stats, _) = fold_component(
            &built.component,
            &built.chains,
            built.terminals.len() as u64,
            &Bound::synthetic("net"),
            &|p| Ok(p.to_string()),
            NO_LIMIT,
            true,
        )
        .unwrap() else {
            panic!("the flat and folded graph should be certified")
        };
        if changed {
            assert_eq!(stats.pair_evaluations, stats.part_pairs);
        } else {
            assert_eq!(stats.pair_evaluations, 2);
            assert!(stats.pair_evaluations < stats.part_pairs);
        }
    }
}

/// L1 (settle order): with equal weights through several spines the tally's path is the one
/// Dijkstra settles first, and the fold does not need it: distance, class and crossings are those
/// of every tight path, whatever the order of the vertices and edges. Shortest paths are ordered
/// by (weight, hops) (RT-ARCH-1007), so a graph whose edges all weigh nothing (every figure
/// unstated) has the minimum-hop paths for its shortest: it is certified and equals the tally.
#[test]
fn l1_settle_order_does_not_change_what_a_tight_path_reads_and_zero_weights_are_certified() {
    let mut rng = Rng(7);
    for _ in 0..50 {
        let built = tied(3).build(&mut rng, true);
        assert_eq!(compare(&built, NO_LIMIT), Some(true));
    }
    let mut zero = tied(2);
    for c in &mut zero.chains {
        c.w = [0, 0, 0];
    }
    let built = zero.build(&mut rng, true);
    assert_eq!(compare(&built, NO_LIMIT), Some(true));
}

/// L3 (adjacency order): the minimum-hop extremes and the marks do not depend on the order of
/// the edges; the fold reads them as a min and a max over tight classes. The same graph in 50
/// edge and vertex orders gives one tally and one fold, and they agree.
#[test]
fn l3_adjacency_order_does_not_change_the_extremes() {
    let mut spec = tied(3);
    // One spine joined by a heavier chain too: the extremes differ from the least.
    spec.chains.push(ChainSpec {
        a: 0,
        b: 2,
        w: [2, 9, 2],
        steps: vec![0],
        unstated: false,
    });
    let mut rng = Rng(11);
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..50 {
        let built = spec.build(&mut rng, true);
        assert_eq!(compare(&built, NO_LIMIT), Some(true));
        let Folded::Certified(fold, _, _) = fold_component(
            &built.component,
            &built.chains,
            built.terminals.len() as u64,
            &Bound::synthetic("net"),
            &|p| Ok(format!("t{p}")),
            NO_LIMIT,
            true,
        )
        .unwrap() else {
            panic!("certified above");
        };
        let spread = match fold.path_spread {
            crate::verilog_latency::FoldSpread::Exact { worst_half_ps, .. } => worst_half_ps,
            _ => unreachable!(),
        };
        seen.insert(spread);
    }
    assert_eq!(seen.len(), 1, "the spread depends on the order: {seen:?}");
    assert!(seen.iter().next().copied().unwrap() > 0);
}

/// L5 (the two-chain certificate): two anchors that are not adjacent and share a weight-tight and
/// a hop-tight neighbour are `wmin + wmin` apart through exactly two chains; adjacent anchors, no
/// common tight neighbour and an ambiguity of steps are each refused.
#[test]
fn l5_two_chain_certificate() {
    let mut rng = Rng(3);
    // Certified: distance is the two chains plus the two terminal chains.
    let built = tied(2).build(&mut rng, false);
    assert_eq!(compare(&built, NO_LIMIT), Some(true));
    let Folded::Certified(fold, _, _) = fold_component(
        &built.component,
        &built.chains,
        built.terminals.len() as u64,
        &Bound::synthetic("net"),
        &|p| Ok(format!("t{p}")),
        NO_LIMIT,
        true,
    )
    .unwrap() else {
        panic!("certified above");
    };
    // 6 (terminal chain) + 7 (a chain) + 7 + 6.
    assert_eq!(fold.worst_half_ps, 26);

    let refused = |spec: &Spec, what: &str| {
        let built = spec.build(&mut Rng(5), false);
        let folded = fold_component(
            &built.component,
            &built.chains,
            built.terminals.len() as u64,
            &Bound::synthetic("net"),
            &|p| Ok(format!("t{p}")),
            NO_LIMIT,
            true,
        )
        .unwrap();
        match folded {
            Folded::NotCertified(why) => {
                assert_eq!(compare(&built, NO_LIMIT), Some(false), "{what}");
                why
            }
            Folded::Certified(..) => panic!("{what}: certified"),
        }
    };
    // Adjacent anchors: the joining chain is the shortest path when nothing around it weighs as
    // little, and the fold then equals the tally (RT-ARCH-1007); a dearer joining chain leaves
    // the pair to the paths around it, which the fold does not know.
    let mut adjacent = tied(2);
    adjacent.chains.push(ChainSpec {
        a: 0,
        b: 1,
        w: [1, 1, 1],
        steps: vec![0],
        unstated: false,
    });
    for seed in 0..20 {
        let built = adjacent.build(&mut Rng(seed), true);
        assert_eq!(compare(&built, NO_LIMIT), Some(true), "adjacent {seed}");
    }
    let mut dear = tied(2);
    dear.chains.push(ChainSpec {
        a: 0,
        b: 1,
        w: [20, 20, 20],
        steps: vec![0],
        unstated: false,
    });
    assert!(refused(&dear, "dear adjacent").contains("around"));
    // The cheapest pair of chains weighs 20. Every longer path would weigh at least 21,
    // even though neither spine is individually weight-tight for both leaves.
    let mut apart = tied(2);
    for c in &mut apart.chains {
        let cheap = (c.a == 0 && c.b == 2) || (c.a == 1 && c.b == 3);
        c.w = if cheap { [2, 3, 2] } else { [2, 9, 2] };
    }
    for seed in 0..20 {
        let built = apart.build(&mut Rng(seed), true);
        assert_eq!(compare(&built, NO_LIMIT), Some(true), "apart {seed}");
    }
    let mut different_steps = apart.clone();
    different_steps.chains[0].steps = vec![1];
    assert!(
        refused(&different_steps, "different minimum steps").contains("no weight-tight neighbour")
    );
    // At equality the lower bound alone cannot exclude a longer tie.
    for c in &mut apart.chains {
        if c.w == [2, 9, 2] {
            c.w[1] = 10;
        }
    }
    assert!(refused(&apart, "equal lower bound").contains("no weight-tight neighbour"));
    // Ambiguous steps: two tight chains of one leaf with different cables.
    let mut ambiguous = tied(2);
    ambiguous.chains[1].steps = vec![1];
    assert!(refused(&ambiguous, "ambiguous").contains("steps"));
    // A zero-weight chain is certified now: see `l1_settle_order_...`.
}

/// The composed budget is the fold's own: pairs of groups times tight classes. Over it the path
/// spread is not assessed, with words of its own, and everything else is still the tally's.
#[test]
fn over_the_composed_budget_the_path_spread_is_not_assessed_with_its_own_words() {
    let built = tied(3).build(&mut Rng(1), false);
    let bound = Bound::synthetic("net");
    let fold = |budget: u64| {
        let Folded::Certified(fold, _, _) = fold_component(
            &built.component,
            &built.chains,
            built.terminals.len() as u64,
            &bound,
            &|p| Ok(format!("t{p}")),
            budget,
            true,
        )
        .unwrap() else {
            panic!("certified");
        };
        fold
    };
    // 4 terminals on 2 leaves, two parts of 2: the two parts and the pair they make are 3 part
    // pairs, over 3 tight classes at each anchor: the cost is 9.
    let within = fold(9);
    let over = fold(8);
    assert!(matches!(
        within.path_spread,
        crate::verilog_latency::FoldSpread::Exact { .. }
    ));
    match over.path_spread {
        crate::verilog_latency::FoldSpread::NotAssessed(reason) => {
            assert!(reason.contains("pair of terminal groups"), "{reason}");
            assert!(reason.contains("composed fold"), "{reason}");
        }
        _ => panic!("assessed over the budget"),
    }
    assert_eq!(over.worst_half_ps, within.worst_half_ps);
    assert_eq!(over.classes.len(), within.classes.len());
}
