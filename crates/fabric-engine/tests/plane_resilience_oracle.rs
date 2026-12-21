#![cfg(feature = "verilog")]
//! RT-ARCH-742 slice B: exact oracle for the plane resilience analysis. Every small two-plane
//! graph is built from an edge mask (three endpoints, two leaves per plane, one spine per plane or
//! one spine shared by both planes) and every single switch or link-element failure is judged by an
//! independent transitive closure (Floyd-Warshall over the switches, endpoints never transit). The
//! decomposition path, the recompute path and the oracle must agree on every pair count, and a
//! deliberately broken bridge count must fail the oracle.
use fabric_engine::verilog_plane_resilience::{analyze, End, Failing, Link, Net, Params};
use std::collections::BTreeMap;

const ENDPOINTS: usize = 3;
const BITS_PER_PLANE: usize = ENDPOINTS * 2 + 2;
const K: u32 = 2;

fn spine(plane: usize, shared: bool) -> u32 {
    if shared {
        4
    } else {
        4 + plane as u32
    }
}

fn build(mask: u32, shared: bool) -> Net {
    let mut planes = Vec::new();
    for p in 0..2usize {
        let mut links = Vec::new();
        for slot in 0..BITS_PER_PLANE {
            if mask & (1 << (p * BITS_PER_PLANE + slot)) == 0 {
                continue;
            }
            let lane = (p * BITS_PER_PLANE + slot) as u32;
            if slot < ENDPOINTS * 2 {
                links.push(Link {
                    a: End::Endpoint((slot / 2) as u32),
                    b: End::Switch((p * 2 + slot % 2) as u32),
                    elements: vec![lane],
                });
            } else {
                // Both uplinks of a plane are one trunk assembly: a star at the spine.
                links.push(Link {
                    a: End::Switch((p * 2 + slot - ENDPOINTS * 2) as u32),
                    b: End::Switch(spine(p, shared)),
                    elements: vec![lane, 100 + p as u32],
                });
            }
        }
        planes.push(links);
    }
    Net {
        switches: 6,
        endpoints: ENDPOINTS,
        elements: 110,
        judged: vec![true; ENDPOINTS],
        planes,
    }
}

/// Is pair (a, b) connected in plane `p` with these links dead? Floyd-Warshall over switches.
fn connected(net: &Net, p: usize, a: usize, b: usize, dead: &dyn Fn(&Link) -> bool) -> bool {
    let n = 6;
    let mut reach = [[false; 6]; 6];
    for (i, row) in reach.iter_mut().enumerate() {
        row[i] = true;
    }
    for l in net.planes[p].iter().filter(|l| !dead(l)) {
        if let (End::Switch(x), End::Switch(y)) = (l.a, l.b) {
            reach[x as usize][y as usize] = true;
            reach[y as usize][x as usize] = true;
        }
    }
    for via in 0..n {
        for s in 0..n {
            for t in 0..n {
                reach[s][t] |= reach[s][via] && reach[via][t];
            }
        }
    }
    let attach = |e: usize| -> Vec<usize> {
        net.planes[p]
            .iter()
            .filter(|l| !dead(l))
            .filter_map(|l| match (l.a, l.b) {
                (End::Endpoint(x), End::Switch(s)) if x as usize == e => Some(s as usize),
                _ => None,
            })
            .collect()
    };
    let (sa, sb) = (attach(a), attach(b));
    sa.iter().any(|&x| sb.iter().any(|&y| reach[x][y]))
}

fn count(net: &Net, a: usize, b: usize, dead: &dyn Fn(&Link) -> bool) -> u32 {
    (0..2).filter(|&p| connected(net, p, a, b, dead)).count() as u32
}

#[derive(Debug, PartialEq, Eq)]
struct Verdict {
    affected: u64,
    by_lost: BTreeMap<u32, u64>,
    below: u64,
    local: bool,
}

fn oracle(net: &Net, failing: Failing) -> Verdict {
    let dead = |l: &Link| match failing {
        Failing::Switch(s) => [l.a, l.b].contains(&End::Switch(s)),
        Failing::Element(x) => l.elements.contains(&x),
    };
    let none = |_: &Link| false;
    let mut v = Verdict {
        affected: 0,
        by_lost: BTreeMap::new(),
        below: 0,
        local: false,
    };
    let mut hit = Vec::new();
    for a in 0..ENDPOINTS {
        for b in a + 1..ENDPOINTS {
            let (c0, c1) = (count(net, a, b, &none), count(net, a, b, &dead));
            if c1 < c0 {
                v.affected += 1;
                *v.by_lost.entry(c0 - c1).or_default() += 1;
                if c0 >= K && c1 < K {
                    v.below += 1;
                }
                hit.push((a, b));
            }
        }
    }
    v.local = !hit.is_empty() && (0..ENDPOINTS).any(|e| hit.iter().all(|&(a, b)| a == e || b == e));
    v
}

fn failings() -> Vec<Failing> {
    let mut all: Vec<Failing> = (0..6).map(Failing::Switch).collect();
    for x in (0..2 * BITS_PER_PLANE as u32).chain([100, 101]) {
        all.push(Failing::Element(x));
    }
    all
}

/// The number of verdicts the analysis gets wrong, and how many it checked.
fn mismatches(params: Params) -> (usize, usize) {
    let (mut wrong, mut checked) = (0, 0);
    for shared in [false, true] {
        for mask in 0..1u32 << (2 * BITS_PER_PLANE) {
            let net = build(mask, shared);
            let result = analyze(&net, params);
            let cuts: BTreeMap<Failing, _> = result.cuts.iter().map(|c| (c.failing, c)).collect();
            let min = (0..ENDPOINTS)
                .flat_map(|a| (a + 1..ENDPOINTS).map(move |b| (a, b)))
                .map(|(a, b)| count(&net, a, b, &|_| false))
                .min()
                .unwrap();
            if result.min_connected != min {
                wrong += 1;
            }
            for failing in failings() {
                let expected = oracle(&net, failing);
                let actual = match cuts.get(&failing) {
                    Some(c) => Verdict {
                        affected: c.pairs_affected,
                        by_lost: c.pairs_by_lost.clone(),
                        below: c.pairs_below_min,
                        local: c.local,
                    },
                    None => Verdict {
                        affected: 0,
                        by_lost: BTreeMap::new(),
                        below: 0,
                        local: false,
                    },
                };
                checked += 1;
                if actual != expected {
                    wrong += 1;
                }
            }
        }
    }
    (wrong, checked)
}

fn params() -> Params {
    Params {
        min_planes: K,
        force_recompute: false,
        broken_bridge_count: false,
    }
}

#[test]
fn decomposition_matches_the_transitive_closure_on_every_small_two_plane_graph() {
    let (wrong, checked) = mismatches(params());
    assert_eq!(wrong, 0, "of {checked} verdicts");
    assert!(checked > 1_000_000, "{checked}");
}

#[test]
fn recomputation_matches_the_transitive_closure_on_every_small_two_plane_graph() {
    let (wrong, _) = mismatches(Params {
        force_recompute: true,
        ..params()
    });
    assert_eq!(wrong, 0);
}

#[test]
fn a_deliberately_broken_bridge_count_fails_the_oracle() {
    let (wrong, _) = mismatches(Params {
        broken_bridge_count: true,
        ..params()
    });
    assert!(
        wrong > 0,
        "the oracle must catch an off-by-one bridge count"
    );
}
