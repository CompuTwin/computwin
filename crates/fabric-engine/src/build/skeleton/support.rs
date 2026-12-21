//! Physical hub topology is independent of the declaration whose anchors reach it.

use super::super::{
    graph_fabric::Union,
    hop_bound::Adjacency,
    hop_runs::{independent_regions, PlacedRegion},
};
use super::{edge_rows, Anchor, EdgeClass, Raw};
use std::collections::{hash_map::RandomState, HashMap};
use std::hash::{BuildHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

/// Global sites give a placed region its identity. Dense edges and chain masks
/// describe its relative topology and can belong to several different regions.
#[derive(Debug, Default)]
pub struct HubSupport {
    pub hubs: Vec<u32>,
    region: Arc<Region>,
}

#[derive(Debug, Default, PartialEq, Eq, Hash)]
pub struct HubRows {
    pub edges: Vec<EdgeClass>,
    /// Per edge, the chain figures (`SkeletonOf.chains`), one bit each.
    pub edge_chains: Vec<u64>,
    pub(super) mask: u64,
}

#[cfg(test)]
thread_local! { static DENSE_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

impl HubRows {
    fn new(rows: impl Iterator<Item = (EdgeClass, u64)>) -> Self {
        #[cfg(test)]
        DENSE_BUILDS.set(DENSE_BUILDS.get() + 1);
        let (edges, edge_chains): (Vec<_>, Vec<_>) = rows.unzip();
        let mask = edge_chains.iter().fold(0, |mask, bits| mask | bits);
        Self {
            edges,
            edge_chains,
            mask,
        }
    }
}

#[derive(Debug, Default)]
struct Region {
    rows: HubRows,
    adjacency: OnceLock<Adjacency>,
    anchors: Vec<OnceLock<Arc<Anchor>>>,
}

/// A connected program supplies one set of edge facts to its physical placements.
pub(super) struct LocalRows {
    rows: Vec<Raw>,
    pub(super) lanes: u64,
    region: OnceLock<Arc<Region>>,
}

impl LocalRows {
    pub(super) fn new(mut rows: Vec<Raw>) -> Self {
        super::merge_classes(&mut rows);
        let lanes = rows.iter().map(|r| r.lanes).sum();
        Self {
            rows,
            lanes,
            region: OnceLock::new(),
        }
    }
}

pub(super) fn place_regions(
    ordinary: &mut Vec<Raw>,
    regions: &[PlacedRegion<'_, LocalRows>],
) -> Vec<Arc<HubSupport>> {
    let independent = independent_regions(regions, ordinary.iter().flat_map(|r| [r.lo, r.hi]));
    let mut shared = Vec::new();
    for (placed, alone) in regions.iter().zip(independent) {
        let shape = &placed.shape;
        if alone {
            let region = shape.region.get_or_init(|| {
                let rows = shape.rows.iter().map(|r| (r.edge(r.lo, r.hi), r.mask));
                Arc::new(Region::new(HubRows::new(rows), placed.sites.len()))
            });
            shared.push(Arc::new(HubSupport {
                hubs: placed.physical_sites().collect(),
                region: Arc::clone(region),
            }));
        } else {
            ordinary.extend(shape.rows.iter().map(|r| Raw {
                lo: placed.site(r.lo),
                hi: placed.site(r.hi),
                ..r.clone()
            }));
        }
    }
    shared
}

#[derive(Default)]
struct RegionShapes {
    first: OnceLock<Arc<Region>>,
    variants: Mutex<HashMap<u64, Vec<Arc<Region>>>>,
}

impl Region {
    // Look up the expected global endpoints in this placement. Matching copies
    // never allocate a dense edge table or binary-search its hub indexes.
    fn matches(&self, reach: &Reach, classes: &[Raw]) -> bool {
        self.rows
            .edges
            .iter()
            .zip(&self.rows.edge_chains)
            .zip(&reach.edge_ids)
            .all(|((edge, mask), id)| {
                let placed = &classes[*id as usize];
                placed.lo == reach.hubs[edge.lo as usize]
                    && placed.hi == reach.hubs[edge.hi as usize]
                    && *mask == placed.mask
                    && *edge == placed.edge(edge.lo, edge.hi)
            })
    }

    fn new(rows: HubRows, hubs: usize) -> Self {
        Self {
            rows,
            adjacency: OnceLock::new(),
            anchors: (0..hubs).map(|_| OnceLock::new()).collect(),
        }
    }
}

impl std::ops::Deref for HubSupport {
    type Target = HubRows;
    fn deref(&self) -> &Self::Target {
        &self.region.rows
    }
}

impl HubSupport {
    pub(super) fn from_rows(hubs: Vec<u32>, rows: impl Iterator<Item = (EdgeClass, u64)>) -> Self {
        let region = Arc::new(Region::new(HubRows::new(rows), hubs.len()));
        Self { hubs, region }
    }

    pub(crate) fn incident(&self, hub: u32) -> impl Iterator<Item = &EdgeClass> + Clone {
        let adjacency = self.region.adjacency.get_or_init(|| {
            Adjacency::from_edges(self.hubs.len(), self.edges.iter().map(|e| (e.lo, e.hi)))
        });
        adjacency.at(hub).iter().map(|&i| &self.edges[i as usize])
    }

    pub(super) fn anchor(&self, hub: u32) -> Arc<Anchor> {
        Arc::clone(self.region.anchors[hub as usize].get_or_init(|| {
            let incident = self.incident(hub);
            let wmin = incident.clone().map(|edge| edge.wmin).min();
            let hmin = incident.clone().map(|edge| edge.hops).min();
            let words = self.hubs.len().div_ceil(64);
            let mut anchor = Anchor {
                hub,
                wmin,
                hmin,
                weight_tight: vec![0; words],
                hop_tight: vec![0; words],
            };
            for edge in incident {
                let other = if edge.lo == hub { edge.hi } else { edge.lo };
                if Some(edge.wmin) == wmin {
                    anchor.weight_tight[other as usize / 64] |= 1 << (other % 64);
                }
                if Some(edge.hops) == hmin {
                    anchor.hop_tight[other as usize / 64] |= 1 << (other % 64);
                }
            }
            Arc::new(anchor)
        }))
    }

    pub(crate) fn shares_rows(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.region, &other.region)
    }
}

#[derive(Default)]
pub(super) struct Reach {
    pub(super) hubs: Vec<u32>,
    pub(super) edge_ids: Vec<u32>,
    pub(super) regions: Vec<Arc<HubSupport>>,
    support: OnceLock<Arc<HubSupport>>,
}

pub(super) struct Supports {
    row_hash: RandomState,
    regions: Mutex<HashMap<(usize, usize), Arc<RegionShapes>>>,
    part_of: Vec<u32>,
    parts: Vec<Arc<Reach>>,
    unions: Mutex<HashMap<Vec<usize>, Arc<Reach>>>,
}

impl Supports {
    /// Build the components reached by selected anchors in global hub and edge order.
    pub(super) fn new(
        sites: &[u32],
        edges: usize,
        edge_hubs: impl Fn(usize) -> (usize, usize),
        anchors: impl Iterator<Item = usize>,
        regions: &[Arc<HubSupport>],
    ) -> Self {
        let mut parts = Vec::new();
        let mut part_of = vec![u32::MAX; sites.len()];
        let mut anchors = anchors.peekable();
        if anchors.peek().is_some() {
            let mut connected = Union::new(sites.len());
            for edge in 0..edges {
                let (lo, hi) = edge_hubs(edge);
                connected.unite(lo as u32, hi as u32);
            }
            let dense = |s: &u32| sites.binary_search(s).expect("physical hub") as u32;
            for region in regions {
                let mut hubs = region.hubs.iter().map(dense);
                let first = hubs.next().expect("connected region has a hub");
                for other in hubs {
                    connected.unite(first, other);
                }
            }
            let mut selected = vec![u32::MAX; sites.len()];
            for anchor in anchors {
                let part = &mut selected[connected.find(anchor as u32) as usize];
                if *part == u32::MAX {
                    *part = parts.len() as u32;
                    parts.push(Reach::default());
                }
            }
            for (hub, &site) in sites.iter().enumerate() {
                let part = selected[connected.find(hub as u32) as usize];
                part_of[hub] = part;
                if part != u32::MAX {
                    parts[part as usize].hubs.push(site);
                }
            }
            for region in regions {
                let part = part_of[dense(&region.hubs[0]) as usize];
                if part != u32::MAX {
                    let reach = &mut parts[part as usize];
                    reach.regions.push(Arc::clone(region));
                    reach
                        .support
                        .set(Arc::clone(region))
                        .expect("disjoint physical regions");
                }
            }
            for edge in 0..edges {
                let part = part_of[edge_hubs(edge).0];
                if part != u32::MAX {
                    parts[part as usize].edge_ids.push(edge as u32);
                }
            }
        }
        Self {
            row_hash: RandomState::new(),
            regions: Mutex::default(),
            part_of,
            parts: parts.into_iter().map(Arc::new).collect(),
            unions: Mutex::default(),
        }
    }

    pub(super) fn materialize(&self, reach: &Reach, classes: &[Raw]) -> Arc<HubSupport> {
        Arc::clone(reach.support.get_or_init(|| {
            // A domain may cover disjoint regions with interleaved site numbers.
            // Renumber each distinct component into the selected union.
            if !reach.regions.is_empty() {
                let mut rows: Vec<_> = edge_rows(&reach.hubs, classes, &reach.edge_ids).collect();
                for region in &reach.regions {
                    let ranks: Vec<_> = region
                        .hubs
                        .iter()
                        .map(|site| reach.hubs.binary_search(site).expect("reached site") as u32)
                        .collect();
                    rows.extend(
                        region
                            .edges
                            .iter()
                            .zip(&region.edge_chains)
                            .map(|(e, &mask)| {
                                (
                                    EdgeClass {
                                        lo: ranks[e.lo as usize],
                                        hi: ranks[e.hi as usize],
                                        ..e.clone()
                                    },
                                    mask,
                                )
                            }),
                    );
                }
                rows.sort_unstable_by_key(|(e, _)| (e.lo, e.hi, e.hops, e.mark));
                return Arc::new(HubSupport::from_rows(reach.hubs.clone(), rows.into_iter()));
            }
            let size = (reach.hubs.len(), reach.edge_ids.len());
            let shapes = Arc::clone(
                self.regions
                    .lock()
                    .expect("physical region pool")
                    .entry(size)
                    .or_default(),
            );
            let rows = || edge_rows(&reach.hubs, classes, &reach.edge_ids);
            let build = || Arc::new(Region::new(HubRows::new(rows()), size.0));
            let mut new = false;
            let first = shapes.first.get_or_init(|| {
                new = true;
                build()
            });
            let region = if new || first.matches(reach, classes) {
                Arc::clone(first)
            } else {
                // Multiple shapes of this size require an index. Exact comparison
                // still decides identity, including when fingerprints collide.
                let mut hash = self.row_hash.build_hasher();
                for row in rows() {
                    row.hash(&mut hash);
                }
                let mut variants = shapes.variants.lock().expect("physical region variants");
                let candidates = variants.entry(hash.finish()).or_default();
                if let Some(hit) = candidates.iter().find(|r| r.matches(reach, classes)) {
                    Arc::clone(hit)
                } else {
                    let region = build();
                    candidates.push(Arc::clone(&region));
                    region
                }
            };
            Arc::new(HubSupport {
                hubs: reach.hubs.clone(),
                region,
            })
        }))
    }

    pub(super) fn for_anchors(&self, anchors: impl Iterator<Item = usize>) -> Arc<Reach> {
        let mut parts: Vec<_> = anchors.map(|hub| self.part_of[hub] as usize).collect();
        parts.sort_unstable();
        parts.dedup();
        if let [part] = parts.as_slice() {
            return Arc::clone(&self.parts[*part]);
        }
        let mut unions = self.unions.lock().expect("hub support union lock");
        Arc::clone(unions.entry(parts).or_insert_with_key(|parts| {
            let mut reach = Reach::default();
            for &id in parts {
                reach.hubs.extend_from_slice(&self.parts[id].hubs);
                reach.edge_ids.extend_from_slice(&self.parts[id].edge_ids);
                reach.regions.extend(self.parts[id].regions.iter().cloned());
            }
            // Regions can interleave in global site order. Sort the union back into
            // the same order as the original hub and edge tables.
            reach.hubs.sort_unstable();
            reach.edge_ids.sort_unstable();
            Arc::new(reach)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_lane_counts_survive_regional_merging() {
        let mut edge = Raw {
            lo: 0,
            hi: 1,
            hops: 1,
            mark: false,
            lanes: u32::MAX.into(),
            wmin: 0,
            wmax: 0,
            near: (0, 0),
            mask: 1,
        };
        let additional = Raw {
            lanes: 1,
            ..edge.clone()
        };
        assert!(edge.merge(&additional));
        assert_eq!(edge.edge(0, 1).lanes, 1u64 << 32);
    }

    #[test]
    fn repeated_physical_regions_share_edges_and_keep_distinct_sites() {
        let sites = [10, 20, 30, 40, 50, 60, 70, 80, 90, 100];
        let mut classes: Vec<_> = sites
            .chunks_exact(2)
            .map(|ends| Raw {
                lo: ends[0],
                hi: ends[1],
                hops: 1,
                mark: false,
                lanes: 2,
                wmin: 5,
                wmax: 7,
                near: (1, 2),
                mask: 4,
            })
            .collect();
        classes[2].near.1 = 3;
        classes[3].mask = 8;
        classes[4].near.1 = 3;
        let supports = Supports::new(
            &sites,
            classes.len(),
            |edge| (2 * edge, 2 * edge + 1),
            (0..10).step_by(2),
            &[],
        );
        let before = DENSE_BUILDS.get();
        let regions: Vec<_> = (0..10)
            .step_by(2)
            .map(|anchor| {
                supports.materialize(&supports.for_anchors([anchor].into_iter()), &classes)
            })
            .collect();
        assert_eq!(
            DENSE_BUILDS.get() - before,
            3,
            "only distinct relative edge sets are materialized"
        );
        assert_eq!(regions[0].hubs, [10, 20]);
        assert_eq!(regions[1].hubs, [30, 40]);
        assert_eq!(
            regions[0].edges.as_ptr(),
            regions[1].edges.as_ptr(),
            "identical dense physical edges should be stored once"
        );
        assert_eq!(
            regions[0].edge_chains.as_ptr(),
            regions[1].edge_chains.as_ptr()
        );
        let first = regions[0].anchor(0);
        let second = regions[1].anchor(0);
        assert_eq!((first.wmin, first.hmin), (Some(5), Some(1)));
        assert_eq!(first.hop_tight, [2]);
        assert_eq!(first.weight_tight, [2]);
        assert!(Arc::ptr_eq(&first, &second));
        assert!(regions[2].shares_rows(&regions[4]));
        assert_eq!(regions[2].edges[0].near, (1, 3));
        assert_eq!(regions[3].edge_chains, [8]);
    }

    #[test]
    fn shared_and_overlapping_placements_match_every_flat_domain_union() {
        let edge = |lo, hi, mask| Raw {
            lo,
            hi,
            mask,
            hops: 1,
            mark: false,
            lanes: 2,
            wmin: 5,
            wmax: 7,
            near: (1, 2),
        };
        let shape = Arc::new(LocalRows::new(vec![edge(0, 1, 1)]));
        let members = [[10, 40], [20, 30], [50, 70]];
        let placements: Vec<_> = members
            .iter()
            .map(|sites| PlacedRegion {
                base: 0,
                sites,
                shape: Arc::clone(&shape),
            })
            .collect();
        let mut plain = vec![edge(50, 70, 2), edge(70, 90, 4)];
        let mut flat = plain.clone();
        flat.extend(members.iter().map(|&[lo, hi]| edge(lo, hi, 1)));
        super::super::merge_classes(&mut flat);
        let before = DENSE_BUILDS.get();
        let regions = place_regions(&mut plain, &placements);
        assert_eq!(regions.len(), 2);
        assert_eq!(DENSE_BUILDS.get() - before, 1);
        assert!(regions[0].shares_rows(&regions[1]));
        super::super::merge_classes(&mut plain);
        let sites = [10, 20, 30, 40, 50, 70, 90];
        let build = |edges: &[Raw], regions: &[Arc<HubSupport>]| {
            Supports::new(
                &sites,
                edges.len(),
                |i| {
                    (
                        sites.binary_search(&edges[i].lo).unwrap(),
                        sites.binary_search(&edges[i].hi).unwrap(),
                    )
                },
                [0, 1, 4].into_iter(),
                regions,
            )
        };
        let complete = build(&flat, &[]);
        let compact = build(&plain, &regions);
        for subset in 1..8 {
            let anchors = [0, 1, 4]
                .into_iter()
                .enumerate()
                .filter_map(|(i, id)| (subset & (1 << i) != 0).then_some(id));
            let expected = complete.materialize(&complete.for_anchors(anchors.clone()), &flat);
            let actual = compact.materialize(&compact.for_anchors(anchors), &plain);
            assert_eq!(actual.hubs, expected.hubs);
            assert_eq!(actual.region.rows, expected.region.rows);
        }
    }

    #[test]
    fn interleaved_components_have_one_union_in_global_row_order() {
        let sites = [10, 20, 30, 40, 50, 60];
        let edges = [(0, 0), (0, 2), (1, 3), (4, 5)];
        let support = Supports::new(
            &sites,
            edges.len(),
            |id| edges[id],
            [0, 1, 2, 3].into_iter(),
            &[],
        );
        let first = support.for_anchors([0, 2].into_iter());
        assert_eq!(first.hubs, [10, 30]);
        assert_eq!(first.edge_ids, [0, 1]);
        let second = support.for_anchors([1, 3].into_iter());
        assert_eq!(second.hubs, [20, 40]);
        assert_eq!(second.edge_ids, [2]);

        let union = support.for_anchors([0, 2, 3].into_iter());
        let alternate = support.for_anchors([1, 2].into_iter());
        assert!(Arc::ptr_eq(&union, &alternate));
        assert_eq!(union.hubs, [10, 20, 30, 40]);
        assert_eq!(union.edge_ids, [0, 1, 2]);
        assert!(!Arc::ptr_eq(&union, &first));
        assert!(!Arc::ptr_eq(&union, &second));
        assert_eq!(
            support.parts.len(),
            2,
            "no anchor reaches the third component"
        );
    }
}
