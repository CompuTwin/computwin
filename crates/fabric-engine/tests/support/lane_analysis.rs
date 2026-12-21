// Analysis of the lane-diversity designs: wiring, cable chains, reachability domains and installed
// optics are formulas of the design's parameters (racks, planes, rows, spines), checked against the
// product's analyses instead of a saved expansion (RT-ARCH-809). Include with
// `include!("support/topology_analysis.rs");` first, then `include!("support/lane_analysis.rs");`.
#[allow(dead_code)]
mod lane {
    use super::topo;
    use fabric_model::{CableMedium, PortDirection};
    use std::collections::{BTreeMap, BTreeSet};
    include!("rotating_tier_formula.rs");

    macro_rules! note {
        ($bad:ident, $ok:expr, $what:expr $(,)?) => {
            if !$ok {
                $bad.push($what);
            }
        };
    }

    /// One lane-diversity design and its authored dimensions.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Kind {
        /// Whole-MPO32 single trunk: `racks` compute racks of 16 computers, one leaf rack each.
        Single { racks: usize },
        /// Two 800G NIC planes, one leaf and one spine per plane.
        Breakout { racks: usize },
        /// One NIC per plane (`nics` planes), `rows` rows of four 16-computer racks, two leaves per
        /// plane and row, `spines` spines per plane; `positions` strands per cable.
        Fanout {
            nics: usize,
            rows: usize,
            spines: usize,
            uplink_mm: u64,
            positions: u16,
        },
        /// One computer with eight lane planes through dedicated leaf racks in `leaf_rows` rows.
        Lane800 { leaf_rows: usize, faces: usize },
    }

    macro_rules! at {
        ($($a:tt)*) => { format!("DC/HALL/{}", format!($($a)*)) };
    }

    impl Kind {
        pub fn planes(&self) -> usize {
            match self {
                Kind::Single { .. } => 1,
                Kind::Breakout { .. } => 2,
                Kind::Fanout { nics, .. } => *nics,
                Kind::Lane800 { .. } => 8,
            }
        }
        fn racks_per_row(&self) -> usize {
            match self {
                Kind::Single { racks } | Kind::Breakout { racks } => *racks,
                Kind::Fanout { .. } => 4,
                Kind::Lane800 { .. } => 1,
            }
        }
        fn rows(&self) -> usize {
            match self {
                Kind::Fanout { rows, .. } => *rows,
                _ => 1,
            }
        }
        fn per_rack(&self) -> usize {
            if matches!(self, Kind::Lane800 { .. }) {
                1
            } else {
                16
            }
        }
        pub fn computers(&self) -> usize {
            self.rows() * self.racks_per_row() * self.per_rack()
        }
        pub fn positions(&self) -> u16 {
            match self {
                Kind::Single { .. } => 32,
                Kind::Breakout { .. } => 8,
                Kind::Fanout { positions, .. } => *positions,
                Kind::Lane800 { .. } => 2,
            }
        }
        /// Cabled leaf and spine counts.
        fn leaves(&self) -> usize {
            match self {
                Kind::Single { racks } => *racks,
                Kind::Breakout { .. } => 2,
                Kind::Fanout { nics, rows, .. } => nics * rows * 2,
                Kind::Lane800 { .. } => 8,
            }
        }
        fn spines(&self) -> usize {
            match self {
                Kind::Single { racks } => (racks + 1) / 2,
                Kind::Breakout { .. } => 2,
                Kind::Fanout { nics, spines, .. } => nics * spines,
                Kind::Lane800 { .. } => 8,
            }
        }
        fn radix(&self) -> (usize, usize) {
            match self {
                Kind::Single { .. } => (32, 32),
                Kind::Breakout { .. } => (128, 128),
                Kind::Fanout { .. } => (64, 64),
                Kind::Lane800 { .. } => (2, 2),
            }
        }
        /// Compute racks, leaf racks, spine racks.
        fn rack_count(&self) -> usize {
            self.rows() * self.racks_per_row() + self.leaves() + self.spines()
        }
        fn panel_count(&self) -> usize {
            match self {
                Kind::Lane800 { .. } => 1 + 8,
                _ => self.rows() * self.racks_per_row() + self.leaves(),
            }
        }
        fn computer(&self, row: usize, rack: usize, c: usize) -> String {
            match self {
                Kind::Lane800 { .. } => at!("rows[0]/row/racks[0]/rack/node0"),
                _ => at!("rows[{row}]/row/racks[{rack}]/rack/nodes[{c}]/unit"),
            }
        }
        pub fn computer_list(&self) -> Vec<(usize, usize, usize, String)> {
            // (row, rack, computer, path) with the row-local endpoint `rack * 16 + computer`.
            let mut out = Vec::new();
            for row in 0..self.rows() {
                for r in 0..self.racks_per_row() {
                    for c in 0..self.per_rack() {
                        out.push((row, r, c, self.computer(row, r, c)));
                    }
                }
            }
            out
        }
        fn leaf(&self, plane: usize, row: usize, l: usize) -> String {
            match self {
                Kind::Single { .. } => at!("rows[0]/row/leaves[{l}]/rack/leaf"),
                Kind::Breakout { .. } => {
                    at!("rows[0]/row/planes[{plane}]/plane/leaves[0]/rack/leaf")
                }
                Kind::Fanout { .. } => {
                    at!("rows[{row}]/row/planes[{plane}]/plane/leaves[{l}]/rack/leaf")
                }
                Kind::Lane800 { leaf_rows, .. } => {
                    let name = if *leaf_rows == 2 {
                        format!("LEAF_ROW_{}", plane / 4)
                    } else {
                        "LEAF_ROW".to_owned()
                    };
                    at!("{name}/planes[{plane}]/plane/leaves[0]/rack/leaf")
                }
            }
        }
        fn spine(&self, plane: usize, unit: usize) -> String {
            match self {
                Kind::Single { .. } => at!("spine_row/racks[{unit}]/rack/spine"),
                _ => at!("planes[{plane}]/plane/spine_row/racks[{unit}]/rack/spine"),
            }
        }
    }

    pub struct Link {
        pub exact: (String, String),
        /// Spine units name the unit but leave the port to the rotating tier.
        pub spine_unit: Option<String>,
        pub length_mm: u64,
    }

    /// The expected host and uplink cables, as formulas of the dimensions.
    pub fn expected_links(k: &Kind) -> Vec<Link> {
        let mut links = Vec::new();
        let host = |nic: String, leaf_port: String, length_mm: u64| Link {
            exact: topo::sorted_pair(nic, leaf_port),
            spine_unit: None,
            length_mm,
        };
        match k {
            Kind::Single { racks } => {
                for (_, r, c, path) in k.computer_list() {
                    let e = r * 16 + c;
                    links.push(host(
                        format!("{path}/nic0"),
                        format!("{}/p{}", k.leaf(0, 0, e % racks), e / racks),
                        6000,
                    ));
                }
                for s in 0..*racks {
                    for j in 0..16 {
                        // `rt_rotating_tier_ports(SOURCES=RACKS, DESTINATIONS=SPINES, LINKS=16)`
                        let (unit, port) = rotating_destination(s, j, k.spines(), 16);
                        links.push(Link {
                            exact: topo::sorted_pair(
                                format!("{}/p{}", k.leaf(0, 0, s), 16 + j),
                                format!("{}/p{port}", k.spine(0, unit)),
                            ),
                            spine_unit: None,
                            length_mm: 12000,
                        });
                    }
                }
            }
            Kind::Breakout { racks } => {
                for (_, r, c, path) in k.computer_list() {
                    for p in 0..2 {
                        links.push(host(
                            format!("{path}/nic{p}"),
                            format!("{}/p{}", k.leaf(p, 0, 0), r * 16 + c),
                            6000,
                        ));
                    }
                }
                for p in 0..2 {
                    for j in 0..racks * 16 {
                        links.push(host(
                            format!("{}/p{}", k.leaf(p, 0, 0), 64 + j),
                            format!("{}/p{j}", k.spine(p, 0)),
                            12000,
                        ));
                    }
                }
            }
            Kind::Fanout {
                nics,
                rows,
                spines,
                uplink_mm,
                ..
            } => {
                for (row, r, c, path) in k.computer_list() {
                    let e = r * 16 + c;
                    for n in 0..*nics {
                        links.push(host(
                            format!("{path}/nic{n}"),
                            format!("{}/p{}", k.leaf(n, row, e % 2), e / 2),
                            6000,
                        ));
                    }
                }
                for n in 0..*nics {
                    for row in 0..*rows {
                        for l in 0..2 {
                            for j in 0..32 {
                                // `rt_rotating_tier_ports(SOURCES=ROWS*2, DESTINATIONS=SPINES,
                                // LINKS=32)`
                                let (unit, port) =
                                    rotating_destination(row * 2 + l, j, *spines, 32);
                                links.push(Link {
                                    exact: topo::sorted_pair(
                                        format!("{}/p{}", k.leaf(n, row, l), 32 + j),
                                        format!("{}/p{port}", k.spine(n, unit)),
                                    ),
                                    spine_unit: None,
                                    length_mm: *uplink_mm,
                                });
                            }
                        }
                    }
                }
            }
            Kind::Lane800 { .. } => {
                for p in 0..8 {
                    links.push(host(
                        format!("{}/nic{p}", k.computer(0, 0, 0)),
                        format!("{}/p0", k.leaf(p, 0, 0)),
                        5000,
                    ));
                    links.push(host(
                        format!("{}/p1", k.leaf(p, 0, 0)),
                        format!("{}/p0", k.spine(p, 0)),
                        6000,
                    ));
                }
            }
        }
        links
    }

    /// The reachability domains: NIC `n` of every computer, per plane (one domain for a single
    /// trunk).
    fn domains(k: &Kind) -> BTreeSet<BTreeSet<String>> {
        (0..k.planes())
            .map(|p| {
                k.computer_list()
                    .into_iter()
                    .map(|(.., path)| format!("{path}/nic{p}"))
                    .collect()
            })
            .collect()
    }

    pub trait HasFabric {
        fn as_fabric(&self) -> &fabric_model::FabricDef;
    }
    impl HasFabric for fabric_model::FabricDef {
        fn as_fabric(&self) -> &fabric_model::FabricDef {
            self
        }
    }
    impl HasFabric for fabric_engine::model_store::FlatView {
        fn as_fabric(&self) -> &fabric_model::FabricDef {
            &self.fabric
        }
    }

    pub fn violations(native: &(impl HasFabric + ?Sized), k: &Kind) -> Vec<String> {
        let f = native.as_fabric();
        let mut bad = Vec::new();
        let computers = k.computers();
        // Inventory.
        note!(
            bad,
            f.computes.len() == computers,
            format!("computers {}", f.computes.len())
        );
        note!(
            bad,
            f.computes
                .iter()
                .all(|c| c.num_nics as usize == k.planes() && c.ports.len() == k.planes()),
            "one NIC per plane".into(),
        );
        let (leaf_radix, spine_radix) = k.radix();
        let tier = |t: &str| f.switches.iter().filter(|d| d.tier == t).count();
        note!(
            bad,
            tier("leaf") == k.leaves() && tier("spine") == k.spines(),
            "switch counts".into()
        );
        note!(
            bad,
            f.switches.len() == k.leaves() + k.spines(),
            "switch total".into()
        );
        let radix = |t: &str, n: usize| {
            f.switches
                .iter()
                .filter(|d| d.tier == t)
                .all(|d| d.ports.len() == n)
        };
        note!(
            bad,
            radix("leaf", leaf_radix) && radix("spine", spine_radix),
            "switch radix".into()
        );
        note!(
            bad,
            f.racks.len() == k.rack_count(),
            format!("racks {}", f.racks.len())
        );
        note!(
            bad,
            f.panels.len() == k.panel_count(),
            format!("panels {}", f.panels.len())
        );
        bad.extend(
            topo::role_violations(f)
                .into_iter()
                .map(|v| format!("role: {v}")),
        );
        if let Kind::Lane800 { faces, .. } = k {
            // Lane panels: the compute panel has one front face per optic face and one back port per
            // lane; every leaf panel is one whole face.
            for p in &f.panels {
                let compute = p.id.contains("/racks[0]/rack/panel");
                let front = p.front_ports.as_ref().map_or(0, |v| v.len());
                let back = p.back_ports.as_ref().map_or(0, |v| v.len());
                note!(
                    bad,
                    p.positions as usize == front,
                    format!("panel {} front faces", p.id)
                );
                note!(
                    bad,
                    front == if compute { *faces } else { 1 },
                    format!("panel {} faces", p.id)
                );
                note!(
                    bad,
                    back == if compute { 8 } else { 1 },
                    format!("panel {} lanes", p.id)
                );
            }
        } else {
            bad.extend(
                topo::panel_violations(f)
                    .into_iter()
                    .map(|v| format!("panel: {v}")),
            );
        }
        bad.extend(
            topo::rack_violations(f)
                .into_iter()
                .map(|v| format!("rack: {v}")),
        );
        bad.extend(
            topo::placement_violations(f)
                .into_iter()
                .map(|v| format!("placement: {v}")),
        );

        // Wiring: every expected link is realized by exactly one fiber connection.
        let mut actual: BTreeMap<(String, String), (u64, u16, bool)> = BTreeMap::new();
        for c in &f.connections {
            let entry = (
                c.length_nm.map_or(0, |l| l.nm() / 1_000_000),
                c.positions,
                c.medium == CableMedium::Fiber,
            );
            note!(
                bad,
                actual.insert(topo::ends(c), entry).is_none(),
                "duplicate connection".into()
            );
        }
        let links = expected_links(k);
        note!(
            bad,
            actual.len() == links.len(),
            format!("connections {} != {}", actual.len(), links.len())
        );
        let mut claimed = BTreeSet::new();
        let mut unit_ports: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        for link in &links {
            let hit = match &link.spine_unit {
                None => actual.get_key_value(&link.exact),
                Some(unit) => actual.iter().find(|(ends, _)| {
                    let prefix = format!("{unit}/p");
                    (ends.0 == link.exact.0 && ends.1.starts_with(&prefix))
                        || (ends.1 == link.exact.0 && ends.0.starts_with(&prefix))
                }),
            };
            match hit {
                Some((ends, (mm, positions, true)))
                    if *mm == link.length_mm && *positions == k.positions() =>
                {
                    claimed.insert(ends.clone());
                    if let Some(unit) = &link.spine_unit {
                        let end = if ends.0 == link.exact.0 {
                            &ends.1
                        } else {
                            &ends.0
                        };
                        unit_ports
                            .entry(unit.clone())
                            .or_default()
                            .insert(end.rsplit_once("/p").unwrap().1.parse().unwrap());
                    }
                }
                other => note!(bad, false, format!("link {:?}: {other:?}", link.exact)),
            }
        }
        note!(
            bad,
            claimed.len() == actual.len(),
            "a cable that no formula explains".into()
        );
        // The rotating tier fills each spine unit from port 0, each port once.
        for (unit, ports) in &unit_ports {
            note!(
                bad,
                ports.iter().copied().eq(0..ports.len()),
                format!("{unit} ports {ports:?}")
            );
        }
        let mut used = BTreeMap::<&str, usize>::new();
        for c in &f.connections {
            *used.entry(&c.src_path).or_default() += 1;
            *used.entry(&c.dst_path).or_default() += 1;
        }
        note!(
            bad,
            used.values().all(|n| *n == 1),
            "a port is cabled twice".into()
        );
        // Cable chains through the patch panels.
        let view = match fabric_engine::materialization::materialize(f, Default::default()) {
            Ok(view) => view,
            Err(error) => {
                bad.push(format!("materialization: {error}"));
                return bad;
            }
        };
        if matches!(k, Kind::Lane800 { .. }) {
            // Lane panels fan one face out to several lanes, so a chain is checked by its cables:
            // each host connection runs patch, trunk, patch (three cables of the model), each
            // uplink one cable; a compute patch cable carries the lanes of its whole optic face
            // (`8 / faces` connections), every other cable one; every cable is used.
            let Kind::Lane800 { faces, .. } = k else {
                unreachable!()
            };
            let cables: BTreeSet<String> = view.cables.iter().map(|c| c.id.to_string()).collect();
            let mut users = BTreeMap::<&str, usize>::new();
            for c in &f.connections {
                let host = c.src_path.contains("/nic") || c.dst_path.contains("/nic");
                note!(
                    bad,
                    c.segment_cable_ids.len() == if host { 3 } else { 1 },
                    format!("segments of {}", c.src_path)
                );
                for id in &c.segment_cable_ids {
                    *users.entry(id.as_str()).or_default() += 1;
                }
            }
            for id in &cables {
                let want = if id.contains("/patches[") {
                    8 / faces
                } else {
                    1
                };
                note!(
                    bad,
                    users.get(id.as_str()) == Some(&want),
                    format!(
                        "cable {id} carries {:?} lanes, expected {want}",
                        users.get(id.as_str())
                    )
                );
            }
            note!(
                bad,
                users.keys().all(|id| cables.contains(*id)),
                "a connection names no cable".into()
            );
        } else {
            let (chain_bad, _faces) = topo::chain_analysis(f, &view);
            bad.extend(chain_bad.into_iter().map(|v| format!("chain: {v}")));
        }
        note!(
            bad,
            fabric_trust::validate_materialized(f, &view).is_empty(),
            "validate_materialized".into()
        );

        // Reachability domains.
        let got: BTreeSet<BTreeSet<String>> = f
            .required_reachability_domains
            .values()
            .map(|m| m.iter().cloned().collect())
            .collect();
        note!(
            bad,
            got == domains(k) && f.required_reachability_domains.len() == k.planes(),
            "reachability domains".into(),
        );

        // Installed optics: each cabled switch port is covered by exactly one optic (unused cages
        // stay installed, so an optic may cover a port that is not cabled).
        let mut covered = BTreeMap::<&str, usize>::new();
        for t in &f.transceivers {
            for id in &t.connector_ids {
                *covered.entry(id.as_str()).or_default() += 1;
            }
        }
        note!(
            bad,
            covered.values().all(|n| *n == 1),
            "a port is covered by two optics".into()
        );
        let switch_ports: BTreeSet<&str> = f
            .switches
            .iter()
            .flat_map(|d| d.ports.iter().map(|p| p.path.as_str()))
            .filter(|p| used.contains_key(p))
            .collect();
        note!(
            bad,
            switch_ports.iter().all(|p| covered.contains_key(p)),
            "a cabled switch port has no optic".into(),
        );
        // Whole-device checks of the single-computer lane designs: one 800G optic per computer.
        if matches!(k, Kind::Lane800 { .. }) {
            let device = &f.computes[0].path;
            let optics: Vec<_> = f
                .transceivers
                .iter()
                .filter(|t| t.device_path.as_deref() == Some(device))
                .collect();
            note!(
                bad,
                optics.len() == 1,
                "one physical 800G optic, not eight NICs".into()
            );
            if let Some(t) = optics.first() {
                note!(
                    bad,
                    t.capacity_bps == 800_000_000_000 && t.standard_lane_count().ok() == Some(8),
                    "800G optic of eight lanes".into(),
                );
            }
        }

        // Reachability: the product graph's distances between plane-0 NICs agree with the formula
        // graph (computer - leaf - spine) for the plane's leaves.
        if bad.is_empty() {
            let list = k.computer_list();
            let hosts: Vec<String> = list.iter().map(|(.., p)| format!("{p}/nic0")).collect();
            let names: Vec<String> = list.iter().map(|(.., p)| p.clone()).collect();
            let mut edges = Vec::new();
            let plane0 = |p: &str| !p.contains("planes[") || p.contains("planes[0]/");
            for link in &links {
                let ends = [
                    Some(&link.exact.0),
                    Some(&link.exact.1),
                    link.spine_unit.as_ref(),
                ];
                let ports: Vec<&String> = ends
                    .into_iter()
                    .flatten()
                    .filter(|p| !p.is_empty())
                    .collect();
                if ports
                    .iter()
                    .any(|p| p.contains("/nic") && !p.ends_with("/nic0"))
                {
                    continue;
                }
                let devices: Vec<String> = ports
                    .iter()
                    .map(|p| {
                        if p.contains("/spine") && !p.contains("/spine/p") {
                            (*p).clone()
                        } else {
                            p.rsplit_once('/').unwrap().0.to_owned()
                        }
                    })
                    .collect();
                // A spine uplink's devices are the leaf and the spine unit.
                let pair: Vec<String> = if link.spine_unit.is_some() {
                    vec![devices[0].clone(), link.spine_unit.clone().unwrap()]
                } else {
                    devices
                };
                if pair.iter().all(|d| plane0(&format!("{d}/"))) {
                    edges.push((pair[0].clone(), pair[1].clone()));
                }
            }
            if computers > 1 {
                let hops = topo::device_hops(&names, &edges);
                bad.extend(topo::distance_violations(f, &hosts, &hops));
            }
        }
        bad
    }

    /// Other dimensions the design must not satisfy.
    fn wrong_arities(k: &Kind) -> Vec<Kind> {
        match *k {
            Kind::Single { racks } => vec![
                Kind::Single { racks: racks + 1 },
                Kind::Single { racks: racks - 1 },
            ],
            Kind::Breakout { racks } => vec![Kind::Breakout { racks: racks + 1 }],
            Kind::Fanout {
                nics,
                rows,
                spines,
                uplink_mm,
                positions,
            } => vec![
                Kind::Fanout {
                    nics: nics - 1,
                    rows,
                    spines,
                    uplink_mm,
                    positions,
                },
                Kind::Fanout {
                    nics,
                    rows: rows + 1,
                    spines,
                    uplink_mm,
                    positions,
                },
                Kind::Fanout {
                    nics,
                    rows,
                    spines: spines + 1,
                    uplink_mm,
                    positions,
                },
                Kind::Fanout {
                    nics,
                    rows,
                    spines,
                    uplink_mm: uplink_mm + 1000,
                    positions,
                },
            ],
            Kind::Lane800 { leaf_rows, faces } => vec![
                Kind::Lane800 {
                    leaf_rows: 3 - leaf_rows,
                    faces,
                },
                Kind::Lane800 {
                    leaf_rows,
                    faces: faces + 1,
                },
            ],
        }
    }

    /// Deliberately wrong designs: every one must be flagged by `violations`.
    pub fn mutations_are_rejected(native: &(impl HasFabric + ?Sized), k: &Kind) {
        let base_fabric = native.as_fabric();
        assert_eq!(
            violations(base_fabric, k),
            Vec::<String>::new(),
            "the design itself must pass"
        );
        let reject = |what: &str, change: &dyn Fn(&mut fabric_model::FabricDef)| {
            let mut wrong = base_fabric.clone();
            change(&mut wrong);
            assert!(!violations(&wrong, k).is_empty(), "{what} must be rejected");
        };
        let conns = &base_fabric.connections;
        let is_host = |c: &fabric_model::ConnectionDef| {
            c.src_path.contains("/nic") || c.dst_path.contains("/nic")
        };
        let host: Vec<usize> = (0..conns.len()).filter(|i| is_host(&conns[*i])).collect();
        let up: Vec<usize> = (0..conns.len()).filter(|i| !is_host(&conns[*i])).collect();
        reject("removed host link", &|d| {
            d.connections.remove(host[0]);
        });
        reject("removed uplink", &|d| {
            d.connections.remove(up[0]);
        });
        let leaf_end = |c: &fabric_model::ConnectionDef| {
            [&c.src_path, &c.dst_path]
                .into_iter()
                .find(|p| p.contains("/leaf/"))
                .unwrap()
                .clone()
        };
        let set_leaf = |c: &mut fabric_model::ConnectionDef, to: String| {
            if c.src_path.contains("/leaf/") {
                c.src_path = to;
            } else {
                c.dst_path = to;
            }
        };
        reject("swapped host links", &|d| {
            let (a, b) = (host[0], host[host.len() - 1]);
            let (x, y) = (leaf_end(&d.connections[a]), leaf_end(&d.connections[b]));
            assert_ne!(x, y);
            set_leaf(&mut d.connections[a], y);
            set_leaf(&mut d.connections[b], x);
        });
        let spine_end = |c: &fabric_model::ConnectionDef| {
            [&c.src_path, &c.dst_path]
                .into_iter()
                .find(|p| p.contains("/spine/"))
                .unwrap()
                .clone()
        };
        reject("swapped uplink spine ends", &|d| {
            let a = up[0];
            let b = *up
                .iter()
                .find(|i| {
                    spine_end(&conns[**i]).rsplit_once('/').unwrap().0
                        != spine_end(&conns[a]).rsplit_once('/').unwrap().0
                })
                .unwrap();
            let (x, y) = (spine_end(&d.connections[a]), spine_end(&d.connections[b]));
            for (i, to) in [(a, y), (b, x)] {
                let c = &mut d.connections[i];
                if c.src_path.contains("/spine/") {
                    c.src_path = to;
                } else {
                    c.dst_path = to;
                }
            }
        });
        // Two uplinks landing on one spine unit trade spine ports: only the rotating-tier port
        // formula sees it (the Breakout/Lane800 designs wire spines directly; skip them there).
        let same_unit = up.iter().enumerate().find_map(|(n, a)| {
            up[n + 1..].iter().find_map(|b| {
                let (x, y) = (spine_end(&conns[*a]), spine_end(&conns[*b]));
                (x != y && x.rsplit_once('/').unwrap().0 == y.rsplit_once('/').unwrap().0)
                    .then_some((*a, *b))
            })
        });
        if let (Some((a, b)), Kind::Single { .. } | Kind::Fanout { .. }) = (same_unit, k) {
            reject("uplinks swapped on one spine unit", &|d| {
                let (x, y) = (spine_end(&d.connections[a]), spine_end(&d.connections[b]));
                for (i, to) in [(a, y), (b, x)] {
                    let c = &mut d.connections[i];
                    if c.src_path.contains("/spine/") {
                        c.src_path = to;
                    } else {
                        c.dst_path = to;
                    }
                }
            });
        }
        reject("broken cable chain", &|d| {
            d.connections[host[0]].segment_cable_ids.pop();
        });
        reject("wrong cable length", &|d| {
            d.connections[up[0]].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
        });
        reject("wrong computer port role", &|d| {
            d.computes[0].ports[0].direction = PortDirection::Fabric;
        });
        reject("panel capacity", &|d| {
            d.panels[0].positions += 1;
        });
        reject("a leaf short of a port", &|d| {
            d.switches
                .iter_mut()
                .find(|x| x.tier == "leaf")
                .unwrap()
                .ports
                .pop();
        });
        reject("missing installed optic", &|d| {
            let cabled: BTreeSet<&str> = base_fabric
                .connections
                .iter()
                .flat_map(|c| [c.src_path.as_str(), c.dst_path.as_str()])
                .collect();
            let at = d
                .transceivers
                .iter()
                .position(|t| {
                    t.device_path
                        .as_deref()
                        .is_some_and(|p| !p.contains("/nodes[") && !p.contains("/node0"))
                        && t.connector_ids.iter().any(|i| cabled.contains(i.as_str()))
                })
                .unwrap();
            d.transceivers.remove(at);
        });
        reject("domain missing a member", &|d| {
            d.required_reachability_domains
                .values_mut()
                .next()
                .unwrap()
                .pop();
        });
        reject("overlapping rack units", &|d| {
            let leaf = d
                .switches
                .iter()
                .find(|s| s.tier == "leaf")
                .unwrap()
                .path
                .clone();
            let placement = d.device_rack_placements[&leaf].clone();
            let other = d
                .device_rack_placements
                .iter()
                .find(|(key, p)| **key != leaf && p.rack_path == placement.rack_path)
                .unwrap()
                .0
                .clone();
            d.device_rack_placements.get_mut(&other).unwrap().start_u = placement.start_u;
        });
        for wrong in wrong_arities(k) {
            assert!(
                !violations(base_fabric, &wrong).is_empty(),
                "wrong dimensions {wrong:?} must be rejected"
            );
        }
    }
}
