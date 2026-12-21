#![cfg(feature = "verilog")]
//! RT-ARCH-1018 (C3d): the facts a per-term quotient fold must reproduce. A term (a leaf with
//! `E` endpoints, repeated `r` times under one spine per plane) has pair counts that are closed
//! forms in `r`; the flat analysis on the expanded copies for r = 2, 3, 4 pins them, so the fold
//! over one term with multiplicity `r` can be tested against these forms at any `r` without
//! expanding.
use fabric_engine::verilog_plane_resilience::{analyze, End, Failing, Link, Net, Params};

const E: u32 = 2; // endpoints per leaf placement
const PLANES: usize = 2;

/// `r` placements of one leaf term: per plane one leaf switch (one cable element per endpoint)
/// up to that plane's spine through a trunk element per placement.
fn expanded(r: u32) -> Net {
    // Switch ids: spine of plane p = p; leaf of (plane p, placement i) = 2 + p * r + i.
    let mut planes = Vec::new();
    let mut element = 0u32;
    for p in 0..PLANES as u32 {
        let mut links = Vec::new();
        for i in 0..r {
            let leaf = 2 + p * r + i;
            for e in 0..E {
                links.push(Link {
                    a: End::Endpoint(i * E + e),
                    b: End::Switch(leaf),
                    elements: vec![element],
                });
                element += 1;
            }
            links.push(Link {
                a: End::Switch(leaf),
                b: End::Switch(p),
                elements: vec![element],
            });
            element += 1;
        }
        planes.push(links);
    }
    Net {
        switches: 2 + PLANES * r as usize,
        endpoints: (r * E) as usize,
        elements: element as usize,
        judged: vec![true; (r * E) as usize],
        planes,
    }
}

fn params() -> Params {
    Params {
        min_planes: 2,
        force_recompute: false,
        broken_bridge_count: false,
    }
}

#[test]
fn pair_counts_are_closed_forms_in_the_placement_count() {
    for r in 2..=4u32 {
        let result = analyze(&expanded(r), params());
        let endpoints = u64::from(r * E);
        assert_eq!(result.judged_endpoints, endpoints, "r={r}");
        assert_eq!(result.pairs, endpoints * (endpoints - 1) / 2, "r={r}");
        assert!(result.below_min.is_empty(), "r={r}");
        assert_eq!(
            (result.min_connected, result.max_connected),
            (2, 2),
            "r={r}"
        );
        // Losing one leaf switch costs one plane to every pair with an endpoint of that leaf.
        let leaf_cut = result
            .cuts
            .iter()
            .find(|c| matches!(c.failing, Failing::Switch(2)))
            .unwrap_or_else(|| panic!("no cut for the first leaf, r={r}"));
        // Its E endpoints against the other (r-1)*E, and the pairs among its own E endpoints.
        let expected = u64::from(E) * u64::from((r - 1) * E) + u64::from(E * (E - 1) / 2);
        assert_eq!(leaf_cut.pairs_affected, expected, "r={r}");
        assert_eq!(leaf_cut.max_lost, 1, "r={r}");
        assert_eq!(leaf_cut.pairs_below_min, expected, "r={r}");
        // A spine takes the whole plane: every pair across leaves loses one plane and falls below two.
        let spine_cut = result
            .cuts
            .iter()
            .find(|c| matches!(c.failing, Failing::Switch(0)))
            .expect("spine cut");
        // Pairs under one leaf do not use the spine, so they keep both planes.
        let across = result.pairs - u64::from(r) * u64::from(E * (E - 1) / 2);
        assert_eq!(spine_cut.pairs_affected, across, "r={r}");
        assert_eq!(spine_cut.pairs_below_min, across, "r={r}");
    }
}
