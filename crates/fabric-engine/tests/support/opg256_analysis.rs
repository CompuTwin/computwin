// Analysis of the OCP OPG256 designs (RT-ARCH-809): backend (and optional frontend) wiring as
// formulas of the authored dimensions, derived inventory, graph distances against an independent
// formula graph, and the deliberately wrong designs every check must reject. Include after
// topology_analysis.rs.
mod opg {
    use super::topo;
    use fabric_model::{FabricDef, PortDirection};
    use std::collections::BTreeSet;

    /// Path spelling: the verbatim backend netlists (`ROW_0/RACK_n/nodeN`) or the generated full
    /// design (`row/racks[n]/rack/nodes[N]/node`).
    #[derive(Clone, Copy, PartialEq)]
    pub enum Style {
        Netlist,
        Generated,
    }

    /// Authored dimensions: four-computer racks, NICs per computer (16 backend rails, plus two
    /// frontend NICs when present), whether the frontend is cabled.
    #[derive(Clone, Copy)]
    pub struct Spec {
        pub style: Style,
        pub racks: usize,
        pub nics: usize,
        pub frontend: bool,
    }

    pub const RAILS: usize = 16;
    pub const LEAVES: usize = 8;
    pub const LEAF_DOWN: usize = 64;
    pub const UPLINKS: usize = 32;
    pub const LENGTH_MM: u64 = 30000;

    impl Spec {
        pub fn servers(&self) -> usize {
            self.racks * 4
        }
        pub fn switches(&self) -> usize {
            LEAVES + 4 + if self.frontend { 3 } else { 0 }
        }
        /// One rack per switch plus the computer racks.
        pub fn racks_total(&self) -> usize {
            self.racks + self.switches()
        }
        pub fn links(&self) -> usize {
            self.servers() * RAILS
                + LEAVES * UPLINKS
                + if self.frontend {
                    self.servers() * 2 + 2 * UPLINKS
                } else {
                    0
                }
        }
    }

    pub fn nic(st: Style, s: usize, k: usize) -> String {
        match st {
            Style::Netlist => format!("DC/HALL/ROW_0/RACK_{}/node{}/nic{k}", s / 4, s % 4),
            Style::Generated => {
                format!(
                    "DC/HALL/row/racks[{}]/rack/nodes[{}]/node/nic{k}",
                    s / 4,
                    s % 4
                )
            }
        }
    }
    fn leaf(st: Style, l: usize, port: usize) -> String {
        match st {
            Style::Netlist => format!("DC/HALL/ROW_0/LEAF_RACK_{l}/leaf/p{port}"),
            Style::Generated => format!("DC/HALL/row/leaves[{l}]/rack/leaf/p{port}"),
        }
    }
    fn spine(st: Style, p: usize, d: usize, port: usize) -> String {
        match st {
            Style::Netlist => {
                format!("DC/HALL/PLANE_{p}/SPINE_ROW/SPINE_RACK_{d}/spine/p{port}")
            }
            Style::Generated => {
                format!("DC/HALL/planes[{p}]/plane/spine_row/racks[{d}]/rack/spine/p{port}")
            }
        }
    }
    fn fe_leaf(l: usize, port: usize) -> String {
        format!("DC/HALL/row/fe_leaves[{l}]/rack/leaf/p{port}")
    }
    fn fe_spine(port: usize) -> String {
        format!("DC/HALL/fe_spine_row/rack/spine/p{port}")
    }

    /// Expected links: (port, port, positions). Every cable is 30 m.
    ///
    /// Server `s = rack * 4 + node` backend NIC `k` reaches rail leaf `k % 8` at port
    /// `2 * s + k / 8`; leaf `L` uplink `j` (port `64 + j`) reaches plane `L % 2`, spine `j / 16`,
    /// port `(L / 2) * 16 + j % 16`. Frontend: NIC `16 + l` reaches frontend leaf `l` at port
    /// `5 * rack + node`; frontend leaf `l` uplink `k` (port `5 * k + 4`) reaches frontend spine
    /// port `32 * l + k`.
    pub fn expected(sp: &Spec) -> Vec<(String, String, u16)> {
        let st = sp.style;
        let mut links = Vec::new();
        for s in 0..sp.servers() {
            for k in 0..RAILS {
                links.push((nic(st, s, k), leaf(st, k % 8, 2 * s + k / 8), 12));
            }
            if sp.frontend {
                for l in 0..2 {
                    links.push((nic(st, s, 16 + l), fe_leaf(l, 5 * (s / 4) + s % 4), 8));
                }
            }
        }
        for l in 0..LEAVES {
            for j in 0..UPLINKS {
                links.push((
                    leaf(st, l, LEAF_DOWN + j),
                    spine(st, l % 2, j / 16, (l / 2) * 16 + j % 16),
                    16,
                ));
            }
        }
        if sp.frontend {
            for l in 0..2 {
                for k in 0..UPLINKS {
                    links.push((fe_leaf(l, 5 * k + 4), fe_spine(32 * l + k), 16));
                }
            }
        }
        links
    }

    /// Reachability domains: the even rails, the odd rails, the frontend NICs, and (when the
    /// computers carry frontend NICs that are not cabled) one singleton per uncabled NIC.
    pub fn domains(sp: &Spec) -> BTreeSet<BTreeSet<String>> {
        let st = sp.style;
        let set = |pred: &dyn Fn(usize) -> bool| -> BTreeSet<String> {
            (0..sp.servers())
                .flat_map(|s| (0..sp.nics).filter(|k| pred(*k)).map(move |k| (s, k)))
                .map(|(s, k)| nic(st, s, k))
                .collect()
        };
        let mut all = BTreeSet::from([
            set(&|k| k < RAILS && k % 2 == 0),
            set(&|k| k < RAILS && k % 2 == 1),
        ]);
        if sp.frontend {
            all.insert(set(&|k| k >= RAILS));
        } else {
            for s in 0..sp.servers() {
                for k in RAILS..sp.nics {
                    all.insert(BTreeSet::from([nic(st, s, k)]));
                }
            }
        }
        all
    }

    pub fn structure_violations(
        f: &FabricDef,
        sp: &Spec,
        link_rates: Option<&dyn Fn(&str) -> Option<(Option<u64>, Option<u64>)>>,
    ) -> Vec<String> {
        let mut bad = topo::port_use_violations(f);
        bad.extend(topo::placement_violations(f));
        bad.extend(topo::rack_violations(f));
        bad.extend(topo::role_violations(f));
        let mut note = |ok: bool, what: String| {
            if !ok {
                bad.push(what);
            }
        };
        note(
            f.computes.len() == sp.servers(),
            format!("computers {}", f.computes.len()),
        );
        note(
            f.computes.iter().all(|c| c.ports.len() == sp.nics),
            "NICs per computer".into(),
        );
        note(
            f.switches.len() == sp.switches(),
            format!("switches {}", f.switches.len()),
        );
        note(
            f.racks.len() == sp.racks_total(),
            format!("racks {}", f.racks.len()),
        );
        note(f.panels.is_empty(), "no panels".into());
        note(
            f.connections.len() == sp.links(),
            format!("links {}", f.connections.len()),
        );
        note(
            f.connectors.len() == 2 * sp.links(),
            format!("connectors {}", f.connectors.len()),
        );
        note(
            f.connections.iter().all(|c| {
                c.medium == fabric_model::CableMedium::Fiber
                    && c.length_nm.map(|l| l.nm()) == Some(LENGTH_MM * 1_000_000)
            }),
            "30 m fiber".into(),
        );
        // Rack units: computers stack down from unit 41 in 2U steps, switches sit at unit 41.
        for c in &f.computes {
            let node: u32 = c
                .path
                .split('/')
                .find_map(|part| {
                    part.strip_prefix("nodes[")
                        .and_then(|n| n.strip_suffix(']'))
                        .or_else(|| part.strip_prefix("node"))
                        .and_then(|n| n.parse().ok())
                })
                .unwrap_or(99);
            note(
                f.device_rack_placements
                    .get(&c.path)
                    .is_some_and(|p| (p.start_u, p.height_u) == (41 - 2 * node, 2)),
                format!("placement of {}", c.path),
            );
        }
        for s in &f.switches {
            note(
                f.device_rack_placements
                    .get(&s.path)
                    .is_some_and(|p| (p.start_u, p.height_u) == (41, 2)),
                format!("placement of {}", s.path),
            );
        }
        let want: BTreeSet<(String, String, u16)> = expected(sp)
            .into_iter()
            .map(|(a, b, n)| {
                let (a, b) = topo::sorted_pair(a, b);
                (a, b, n)
            })
            .collect();
        let got: BTreeSet<(String, String, u16)> = f
            .connections
            .iter()
            .map(|c| {
                let (a, b) = topo::ends(c);
                (a, b, c.positions)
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
        let actual: BTreeSet<BTreeSet<String>> = f
            .required_reachability_domains
            .values()
            .map(|v| v.iter().cloned().collect())
            .collect();
        note(actual == domains(sp), "reachability domains".into());
        // Optics (when authored) cover each cabled port once and only real device ports.
        if !f.transceivers.is_empty() {
            let mut covered = BTreeSet::new();
            let ports: BTreeSet<&str> = f
                .computes
                .iter()
                .flat_map(|d| d.ports.iter().map(|p| p.path.as_str()))
                .chain(
                    f.switches
                        .iter()
                        .flat_map(|d| d.ports.iter().map(|p| p.path.as_str())),
                )
                .collect();
            for t in &f.transceivers {
                for id in &t.connector_ids {
                    note(
                        ports.contains(id.as_str()),
                        format!("optic face {id} is no port"),
                    );
                    note(
                        covered.insert(id.as_str()),
                        format!("face {id} has two optics"),
                    );
                }
            }
            for c in &f.connections {
                note(
                    covered.contains(c.src_path.as_str()) && covered.contains(c.dst_path.as_str()),
                    format!("cabled face without an optic: {}", c.src_path),
                );
            }
        }
        if let Some(rates) = link_rates {
            // Backend host links run at 400G, uplinks at 800G, frontend host links at 200G, both
            // ends of a link at the same rate.
            for c in &f.connections {
                let class = if c.src_path.contains("/nic") || c.dst_path.contains("/nic") {
                    if c.positions == 8 {
                        200
                    } else {
                        400
                    }
                } else {
                    800
                };
                for seg in &c.segment_cable_ids {
                    note(
                        rates(seg).is_some_and(|(rate, _)| rate == Some(class * 1_000_000_000)),
                        format!("link {seg} rate"),
                    );
                }
            }
        }
        bad
    }

    pub fn distance_violations(f: &FabricDef, sp: &Spec) -> Vec<String> {
        // One NIC on each of two leaves of plane 0 (nic0, nic2) and, with a frontend, one on
        // each frontend leaf (nic16, nic17): same-leaf pairs are two links apart, pairs across
        // leaves of a plane four, pairs across planes unreachable.
        let mut ports = Vec::new();
        for s in 0..sp.servers() {
            ports.extend([0, 2].map(|k| nic(sp.style, s, k)));
            if sp.frontend {
                ports.extend([16, 17].map(|k| nic(sp.style, s, k)));
            }
        }
        let node = |p: &str| {
            if p.contains("/nic") {
                p.to_owned()
            } else {
                topo::split(p).0.to_owned()
            }
        };
        let edges: Vec<(String, String)> = expected(sp)
            .into_iter()
            .map(|(a, b, _)| (node(&a), node(&b)))
            .collect();
        topo::distance_violations(f, &ports, &topo::device_hops(&ports, &edges))
    }

    /// Deliberately wrong designs: each must be flagged.
    pub fn mutations_are_rejected(good: &FabricDef, sp: &Spec) {
        let pos = |f: &FabricDef, pred: &dyn Fn(&fabric_model::ConnectionDef) -> bool| {
            f.connections.iter().position(|c| pred(c)).unwrap()
        };
        let host = |c: &fabric_model::ConnectionDef| {
            c.src_path.contains("/nic") || c.dst_path.contains("/nic")
        };
        let uplink = |c: &fabric_model::ConnectionDef| !host(c);
        for (name, index) in [("host", pos(good, &host)), ("uplink", pos(good, &uplink))] {
            let mut broken = good.clone();
            broken.connections.remove(index);
            assert!(
                !structure_violations(&broken, sp, None).is_empty(),
                "removed {name} link must reject"
            );
        }
        // The graph analysis alone sees a rail leaf cut off from its spines.
        let leaf0 = leaf(sp.style, 0, 0);
        let leaf0 = topo::split(&leaf0).0.to_owned();
        let mut cut = good.clone();
        cut.connections.retain(|c| {
            !(uplink(c) && (c.src_path.starts_with(&leaf0) || c.dst_path.starts_with(&leaf0)))
        });
        assert!(
            !distance_violations(&cut, sp).is_empty(),
            "isolated leaf must reject"
        );
        // Count-preserving swaps inside each leg.
        let swap = |pred: &dyn Fn(&fabric_model::ConnectionDef) -> bool| {
            let mut changed = good.clone();
            let ix: Vec<usize> = good
                .connections
                .iter()
                .enumerate()
                .filter(|(_, c)| pred(c))
                .map(|(i, _)| i)
                .collect();
            let (a, b) = (ix[0], *ix.last().unwrap());
            let first = changed.connections[a].dst_path.clone();
            changed.connections[a].dst_path = changed.connections[b].dst_path.clone();
            changed.connections[b].dst_path = first;
            changed
        };
        let mut legs: Vec<(&str, Box<dyn Fn(&fabric_model::ConnectionDef) -> bool>)> = vec![
            (
                "backend downlink",
                Box::new(move |c| host(c) && c.positions == 12),
            ),
            (
                "uplink",
                Box::new(move |c| !host(c) && !c.src_path.contains("fe_")),
            ),
        ];
        if sp.frontend {
            legs.push((
                "frontend server",
                Box::new(move |c| host(c) && c.positions == 8),
            ));
            legs.push((
                "frontend uplink",
                Box::new(|c| c.src_path.contains("fe_leaves")),
            ));
        }
        for (name, pred) in legs {
            let changed = swap(&*pred);
            assert!(
                !structure_violations(&changed, sp, None).is_empty(),
                "{name} swap must reject"
            );
        }
        let wrong = Spec {
            racks: sp.racks - 1,
            ..*sp
        };
        assert!(
            !structure_violations(good, &wrong, None).is_empty(),
            "wrong population must reject"
        );
        let mut role = good.clone();
        role.computes[0].ports[0].direction = PortDirection::Fabric;
        assert!(
            !structure_violations(&role, sp, None).is_empty(),
            "role mutation must reject"
        );
        let mut length = good.clone();
        length.connections[0].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
        assert!(
            !structure_violations(&length, sp, None).is_empty(),
            "length mutation must reject"
        );
        if !good.transceivers.is_empty() {
            let mut optics = good.clone();
            optics.transceivers.pop();
            assert!(
                !structure_violations(&optics, sp, None).is_empty(),
                "missing optic must reject"
            );
        }
        let mut domain = good.clone();
        let key = domain
            .required_reachability_domains
            .keys()
            .next()
            .unwrap()
            .clone();
        domain
            .required_reachability_domains
            .get_mut(&key)
            .unwrap()
            .pop();
        assert!(
            !structure_violations(&domain, sp, None).is_empty(),
            "short domain must reject"
        );
    }
}
