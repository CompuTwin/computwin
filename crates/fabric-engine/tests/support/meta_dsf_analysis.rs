// Analysis of the Meta DSF design family (RT-ARCH-809): wiring as formulas of the authored
// dimensions, the derived inventory, graph distances against an independent formula graph, and
// the deliberately wrong designs every check must reject. Include after topology_analysis.rs.
mod dsf {
    use super::topo;
    use fabric_model::{FabricDef, PortDirection};
    use std::collections::BTreeSet;

    mod rotating {
        include!("rotating_tier_formula.rs");
    }

    /// Authored dimensions: rows, compute racks per row, computers per rack, one NIC and one
    /// leaf (per row) per plane, spines per plane, uplinks per leaf, patch panels per compute
    /// rack (the structural counterpart keeps them unused).
    #[derive(Clone, Copy)]
    pub struct Spec {
        pub rows: usize,
        pub racks: usize,
        pub nodes: usize,
        pub planes: usize,
        pub spines: usize,
        pub uplinks: usize,
        pub panels_per_rack: usize,
    }

    pub const SOURCE: Spec = Spec {
        rows: 4,
        racks: 8,
        nodes: 8,
        planes: 8,
        spines: 2,
        uplinks: 64,
        panels_per_rack: 0,
    };

    impl Spec {
        pub fn hosts_per_row(&self) -> usize {
            self.racks * self.nodes
        }
        pub fn hosts(&self) -> usize {
            self.rows * self.hosts_per_row()
        }
        pub fn leaves(&self) -> usize {
            self.rows * self.planes
        }
        pub fn switches(&self) -> usize {
            self.leaves() + self.planes * self.spines
        }
        pub fn racks_total(&self) -> usize {
            self.rows * (self.racks + 1) + self.planes
        }
        pub fn links(&self) -> usize {
            self.hosts() * self.planes + self.leaves() * self.uplinks
        }
    }

    pub fn nic(r: usize, n: usize, p: usize, s: &Spec) -> String {
        format!(
            "DC/HALL/rows[{r}]/row/racks[{}]/unit/nodes[{}]/unit/nic{p}",
            n / s.nodes,
            n % s.nodes
        )
    }
    pub fn leaf(r: usize, p: usize, port: usize) -> String {
        format!("DC/HALL/rows[{r}]/row/leaf_racks[0]/unit/leaves[{p}]/unit/p{port}")
    }
    pub fn spine(p: usize, d: usize, port: usize) -> String {
        format!("DC/HALL/planes[{p}]/plane/spine_row/rack/spines[{d}]/unit/p{port}")
    }

    /// Computer `n` of a row has NIC `p` on leaf `p` of its row, port `n` (15 m). Leaf `p` of row
    /// `r` uplink `k` leaves port `64 + k` for the spine and spine port of the rotating tier
    /// `rt_rotating_tier_ports(SOURCES=rows, DESTINATIONS=spines, LINKS_PER_SOURCE=uplinks)` of
    /// plane `p` (`rotating_tier_formula.rs`, 10 m): one source per row.
    pub fn expected(s: &Spec) -> Vec<(String, String, u64)> {
        let mut links = Vec::new();
        for r in 0..s.rows {
            for n in 0..s.hosts_per_row() {
                for p in 0..s.planes {
                    links.push((nic(r, n, p, s), leaf(r, p, n), 15000));
                }
            }
            for p in 0..s.planes {
                for k in 0..s.uplinks {
                    let (d, port) = rotating::rotating_destination(r, k, s.spines, s.uplinks);
                    links.push((leaf(r, p, 64 + k), spine(p, d, port), 10000));
                }
            }
        }
        links
    }

    pub fn structure_violations(f: &FabricDef, s: &Spec, ordinals: bool) -> Vec<String> {
        let mut bad = topo::port_use_violations(f);
        bad.extend(topo::placement_violations(f));
        bad.extend(topo::rack_violations(f));
        bad.extend(topo::transceiver_violations(f));
        bad.extend(topo::role_violations(f));
        bad.extend(topo::panel_violations(f));
        let mut note = |ok: bool, what: String| {
            if !ok {
                bad.push(what);
            }
        };
        note(
            f.computes.len() == s.hosts(),
            format!("hosts {}", f.computes.len()),
        );
        note(
            f.computes.iter().all(|c| c.ports.len() == s.planes),
            "one NIC per plane".into(),
        );
        note(
            f.switches.len() == s.switches(),
            format!("switches {}", f.switches.len()),
        );
        note(
            f.switches.iter().all(|d| d.ports.len() == 128),
            "switch radix".into(),
        );
        note(
            f.racks.len() == s.racks_total(),
            format!("racks {}", f.racks.len()),
        );
        note(
            f.panels.len() == s.rows * s.racks * s.panels_per_rack,
            format!("panels {}", f.panels.len()),
        );
        note(
            f.panels
                .iter()
                .all(|p| p.positions as usize == s.nodes * s.planes),
            "panel faces: one per computer NIC of a rack".into(),
        );
        // Panels the wiring does not use: no connection or segment names a panel face.
        note(
            f.connections
                .iter()
                .all(|c| !c.src_path.contains("/panel") && !c.dst_path.contains("/panel")),
            "unused panels".into(),
        );
        note(
            f.connections.len() == s.links(),
            format!("links {}", f.connections.len()),
        );
        note(
            f.connectors.len() == 2 * s.links(),
            format!("connectors {}", f.connectors.len()),
        );
        note(
            f.connections
                .iter()
                .all(|c| c.positions == 12 && c.medium == fabric_model::CableMedium::Fiber),
            "12-position fiber".into(),
        );
        note(
            f.transceivers.len() == f.computes.len() * s.planes + f.switches.len() * 128,
            format!("transceivers {}", f.transceivers.len()),
        );
        note(
            f.required_reachability_domains.len() == s.planes,
            "domain count".into(),
        );
        for p in 0..s.planes {
            let want: BTreeSet<String> = (0..s.rows)
                .flat_map(|r| (0..s.hosts_per_row()).map(move |n| (r, n)))
                .map(|(r, n)| nic(r, n, p, s))
                .collect();
            let got: BTreeSet<String> = f
                .required_reachability_domains
                .get(&format!("domain:plane{p}"))
                .map(|v| v.iter().cloned().collect())
                .unwrap_or_default();
            note(got == want, format!("plane {p} membership"));
            if ordinals {
                let node = f
                    .graph_hierarchy
                    .iter()
                    .find(|n| n.path == format!("DC/HALL/planes[{p}]/plane"));
                note(
                    node.is_some_and(|n| n.logical_plane_ordinal.map(Into::into) == Some(p as u32)),
                    format!("plane {p} ordinal"),
                );
            }
        }
        let want: BTreeSet<(String, String, u64)> = expected(s)
            .into_iter()
            .map(|(a, b, l)| {
                let (a, b) = topo::sorted_pair(a, b);
                (a, b, l)
            })
            .collect();
        let got: BTreeSet<(String, String, u64)> = f
            .connections
            .iter()
            .map(|c| {
                let (a, b) = topo::ends(c);
                (a, b, c.length_nm.map_or(0, |l| l.nm() / 1_000_000))
            })
            .collect();
        note(
            got == want,
            format!(
                "wiring differs: {} vs {}, first missing {:?}",
                got.len(),
                want.len(),
                want.difference(&got).next()
            ),
        );
        bad
    }

    pub fn distance_violations(f: &FabricDef, s: &Spec) -> Vec<String> {
        let hosts: Vec<String> = (0..s.rows)
            .flat_map(|r| (0..s.hosts_per_row()).map(move |n| (r, n)))
            .map(|(r, n)| nic(r, n, 0, s))
            .collect();
        let node = |p: &str| {
            if p.contains("/nodes[") {
                p.to_owned()
            } else {
                topo::split(p).0.to_owned()
            }
        };
        let edges: Vec<(String, String)> = expected(s)
            .into_iter()
            .map(|(a, b, _)| (node(&a), node(&b)))
            .collect();
        topo::distance_violations(f, &hosts, &topo::device_hops(&hosts, &edges))
    }

    /// Deliberately wrong designs: each must be flagged.
    pub fn mutations_are_rejected(good: &FabricDef, s: &Spec, ordinals: bool) {
        let pos = |f: &FabricDef, pred: &dyn Fn(&fabric_model::ConnectionDef) -> bool| {
            f.connections.iter().position(|c| pred(c)).unwrap()
        };
        let host = |c: &fabric_model::ConnectionDef| {
            c.src_path.contains("/nodes[") || c.dst_path.contains("/nodes[")
        };
        let up = |c: &fabric_model::ConnectionDef| !host(c);
        for (name, index) in [("host", pos(good, &host)), ("leaf-spine", pos(good, &up))] {
            let mut broken = good.clone();
            broken.connections.remove(index);
            assert!(
                !structure_violations(&broken, s, ordinals).is_empty(),
                "removed {name} link must reject"
            );
        }
        // The graph analysis alone sees a leaf cut off from the spines.
        let mut cut = good.clone();
        cut.connections.retain(|c| {
            !(up(c)
                && c.src_path
                    .contains("rows[0]/row/leaf_racks[0]/unit/leaves[0]/"))
        });
        assert!(
            !distance_violations(&cut, s).is_empty(),
            "isolated leaf must reject"
        );
        // A miswired pair: two uplinks of different rows trade spine ports.
        let ups: Vec<usize> = good
            .connections
            .iter()
            .enumerate()
            .filter(|(_, c)| up(c))
            .map(|(i, _)| i)
            .collect();
        let (a, b) = (ups[0], ups[ups.len() / 2]);
        let mut swapped = good.clone();
        let (da, db) = (
            swapped.connections[a].dst_path.clone(),
            swapped.connections[b].dst_path.clone(),
        );
        assert_ne!(da, db);
        swapped.connections[a].dst_path = db;
        swapped.connections[b].dst_path = da;
        assert!(
            !structure_violations(&swapped, s, ordinals).is_empty(),
            "swapped endpoints must reject"
        );
        // Two uplinks landing on one spine trade its ports: the rotating-tier port is wrong.
        let traded = topo::same_device_port_swap(good, &ups).expect("a spine with two uplinks");
        assert!(
            !structure_violations(&traded, s, ordinals).is_empty(),
            "uplinks trading ports on one spine must reject"
        );
        // Wrong arity and population.
        let wrong = Spec { uplinks: 32, ..*s };
        assert!(
            !structure_violations(good, &wrong, ordinals).is_empty(),
            "wrong arity must reject"
        );
        let wrong = Spec {
            rows: s.rows - 1,
            ..*s
        };
        assert!(
            !structure_violations(good, &wrong, ordinals).is_empty(),
            "wrong row count must reject"
        );
        let mut role = good.clone();
        role.computes[0].ports[0].direction = PortDirection::Fabric;
        assert!(
            !structure_violations(&role, s, ordinals).is_empty(),
            "role mutation must reject"
        );
        let mut length = good.clone();
        length.connections[pos(good, &up)].length_nm =
            Some(fabric_model::Length::from_nm(1_000_000));
        assert!(
            !structure_violations(&length, s, ordinals).is_empty(),
            "length mutation must reject"
        );
        let mut optics = good.clone();
        optics.transceivers.pop();
        assert!(
            !structure_violations(&optics, s, ordinals).is_empty(),
            "missing optic must reject"
        );
        if s.panels_per_rack > 0 {
            let mut panel = good.clone();
            panel.panels[0].back_ports.as_mut().unwrap().pop();
            assert!(
                !structure_violations(&panel, s, ordinals).is_empty(),
                "short panel must reject"
            );
        }
    }
}
