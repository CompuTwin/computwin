// Analysis of the configured cloud designs (AWS EFA and Azure AI inspired): wiring, cable chains,
// NVLink, placement and constraints are formulas of the design's parameters (compute racks, row
// width, planes, leaf and spine counts), checked against the product's analyses instead of a saved
// expansion (RT-ARCH-809). Include with `include!("support/topology_analysis.rs");` first, then
// `include!("support/cloud_analysis.rs");`.
#[allow(dead_code)]
mod cloud {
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

    pub const PLANES: usize = 4;
    pub const COMPUTERS_PER_RACK: usize = 8;
    pub const GPUS: usize = 8;
    pub const TRAYS: usize = 8;

    /// The design family: the constants of its HDL libraries.
    #[derive(Clone, Copy, Debug)]
    pub struct Family {
        pub leaves_per_row: usize,
        pub spines_per_plane: usize,
        pub leaf_radix: usize,
        pub spine_radix: usize,
        pub max_rows: usize,
        /// Leaf uplinks per row-width unit (`UPLINKS = width * uplinks_per_width`).
        pub uplinks_per_width: usize,
        pub uplink_mm: u64,
        pub rate_bps: u64,
        /// AWS leaf `l` serves plane `l % 4` from half `l / 4`; Azure leaf `l` is plane `l`.
        pub two_leaf_halves: bool,
    }

    pub const AWS: Family = Family {
        leaves_per_row: 8,
        spines_per_plane: 2,
        leaf_radix: 64,
        spine_radix: 64,
        max_rows: 2,
        uplinks_per_width: 4,
        uplink_mm: 15000,
        rate_bps: 400_000_000_000,
        two_leaf_halves: true,
    };
    pub const AZURE: Family = Family {
        leaves_per_row: 4,
        spines_per_plane: 5,
        leaf_radix: 128,
        spine_radix: 128,
        max_rows: 9,
        uplinks_per_width: 8,
        uplink_mm: 30000,
        rate_bps: 800_000_000_000,
        two_leaf_halves: false,
    };

    /// A family at a compute-rack population.
    #[derive(Clone, Copy, Debug)]
    pub struct Spec {
        pub family: Family,
        pub racks: usize,
    }

    impl Spec {
        /// Racks per row: the smallest row count that divides the population evenly (rows of at
        /// most eight racks); a population with no even split fills rows of eight.
        pub fn width(&self) -> usize {
            let first = self.racks.div_ceil(8);
            (first..=self.family.max_rows)
                .find(|rows| self.racks % rows == 0)
                .map_or(8, |rows| self.racks / rows)
        }
        pub fn rows(&self) -> usize {
            self.racks.div_ceil(self.width())
        }
        pub fn racks_in_row(&self, row: usize) -> usize {
            self.width().min(self.racks - row * self.width())
        }
        pub fn computers(&self) -> usize {
            self.racks * COMPUTERS_PER_RACK
        }
        pub fn uplinks(&self) -> usize {
            self.width() * self.family.uplinks_per_width
        }
        /// Height of a leaf rack's panel in U: 32 faces per rack of the row, 24 per U.
        pub fn leaf_panel_u(&self) -> u32 {
            ((self.width() * 32 + 23) / 24) as u32
        }
        /// Spine unit receiving uplink `k` of source `s`: the rotating tier.
        fn sources(&self) -> usize {
            self.rows() * if self.family.two_leaf_halves { 2 } else { 1 }
        }
    }

    fn rack(row: usize, j: usize) -> String {
        format!("DC/HALL/rows[{row}]/row/racks[{j}]/unit")
    }
    fn computer(row: usize, j: usize, c: usize) -> String {
        format!("{}/computers[{c}]/unit", rack(row, j))
    }
    fn leaf_rack(row: usize) -> String {
        format!("DC/HALL/rows[{row}]/row/leaf")
    }
    fn spine_rack(p: usize) -> String {
        format!("DC/HALL/planes[{p}]/plane/spine_row/rack")
    }

    /// Position of the decimal string of `value` among the strings of `first..first+count`.
    pub fn lexical_rank(value: usize, first: usize, count: usize) -> usize {
        let text = value.to_string();
        (0..count)
            .filter(|i| (first + i).to_string() < text)
            .count()
    }

    pub struct Link {
        pub ends: (String, String),
        pub length_mm: u64,
        pub faces: Vec<String>,
        /// Spine uplinks name the unit but not the port (the rotating tier chooses it).
        pub spine_unit: Option<String>,
    }

    pub fn computer_ports(s: &Spec) -> Vec<(usize, usize, usize, usize)> {
        // (row, rack in row, computer in rack, ordinal in row)
        let mut out = Vec::new();
        for row in 0..s.rows() {
            for j in 0..s.racks_in_row(row) {
                for c in 0..COMPUTERS_PER_RACK {
                    out.push((row, j, c, j * COMPUTERS_PER_RACK + c));
                }
            }
        }
        out
    }

    pub fn expected_links(s: &Spec) -> Vec<Link> {
        let f = &s.family;
        let mut links = Vec::new();
        for (row, j, c, ordinal) in computer_ports(s) {
            let count = s.racks_in_row(row) * COMPUTERS_PER_RACK;
            for p in 0..PLANES {
                let (leaf, port) = if f.two_leaf_halves {
                    (p + (ordinal % 2) * 4, ordinal / 2)
                } else {
                    (p, ordinal)
                };
                let fc = p * 8 + lexical_rank(ordinal, j * COMPUTERS_PER_RACK, COMPUTERS_PER_RACK);
                let fl = p * count + lexical_rank(ordinal, 0, count);
                let mut faces = vec![
                    format!("{}/panel/b{fc}", rack(row, j)),
                    format!("{}/panel/f{fc}", rack(row, j)),
                    format!("{}/panel/b{fl}", leaf_rack(row)),
                    format!("{}/panel/f{fl}", leaf_rack(row)),
                ];
                faces.sort();
                links.push(Link {
                    ends: topo::sorted_pair(
                        format!("{}/nic{p}", computer(row, j, c)),
                        format!("{}/leaves[{leaf}]/unit/p{port}", leaf_rack(row)),
                    ),
                    length_mm: 4000,
                    faces,
                    spine_unit: None,
                });
            }
        }
        // Uplink `k` of source `s` (a leaf half of a row) lands on spine unit `(s + k) % units`.
        for row in 0..s.rows() {
            for leaf in 0..f.leaves_per_row {
                let (p, half) = if f.two_leaf_halves {
                    (leaf % 4, leaf / 4)
                } else {
                    (leaf, 0)
                };
                let source = if f.two_leaf_halves {
                    row * 2 + half
                } else {
                    row
                };
                for k in 0..s.uplinks() {
                    // `rt_rotating_tier_ports(SOURCES, DESTINATIONS=spines, LINKS=uplinks)`
                    let (unit, port) =
                        rotating_destination(source, k, f.spines_per_plane, s.uplinks());
                    links.push(Link {
                        ends: topo::sorted_pair(
                            format!(
                                "{}/leaves[{leaf}]/unit/p{}",
                                leaf_rack(row),
                                f.leaf_radix / 2 + k
                            ),
                            format!("{}/spines[{unit}]/unit/p{port}", spine_rack(p)),
                        ),
                        length_mm: f.uplink_mm,
                        faces: Vec::new(),
                        spine_unit: None,
                    });
                }
            }
        }
        links
    }

    /// Extracted analytical view of a stored cloud physical snapshot for structural and mutation checks.
    #[derive(Clone)]
    pub struct AnalysisModel {
        pub fabric: fabric_model::FabricDef,
        pub has_bandwidth_scopes: bool,
        pub has_isolation_findings: bool,
        pub has_power_assessments: bool,
        pub link_configurations: Vec<fabric_engine::term_graph::ConfiguredClass>,
    }

    pub trait IntoAnalysisModel {
        fn to_analysis_model(&self) -> std::borrow::Cow<'_, AnalysisModel>;
    }

    impl IntoAnalysisModel for AnalysisModel {
        fn to_analysis_model(&self) -> std::borrow::Cow<'_, AnalysisModel> {
            std::borrow::Cow::Borrowed(self)
        }
    }

    impl IntoAnalysisModel for fabric_engine::model_store::StoredModel {
        fn to_analysis_model(&self) -> std::borrow::Cow<'_, AnalysisModel> {
            std::borrow::Cow::Owned(AnalysisModel::from_stored(self))
        }
    }

    impl AnalysisModel {
        pub fn from_stored(stored: &fabric_engine::model_store::StoredModel) -> Self {
            let fabric = stored.fabric().expect("stored fabric");
            let disclosures = stored.disclosures().expect("stored disclosures");
            let has_bandwidth_scopes =
                fabric_engine::term_graph::producer_fact(stored, "bandwidth_constraints")
                    .expect("bandwidth_constraints fact")
                    .is_some_and(|val| match val {
                        serde_json::Value::Array(items) => !items.is_empty(),
                        other => other
                            .get("scopes")
                            .and_then(|s| s.as_object())
                            .is_some_and(|m| !m.is_empty()),
                    });
            let link_configurations =
                fabric_engine::term_graph::link_configurations(stored).expect("link configs");
            Self {
                fabric,
                has_bandwidth_scopes,
                has_isolation_findings: !disclosures.isolation_findings.is_empty(),
                has_power_assessments: !disclosures.power_budgets.is_empty(),
                link_configurations,
            }
        }
    }

    /// Every violation of the cloud structure the spec requires. Empty means the design is right.
    pub fn violations<M: IntoAnalysisModel + ?Sized>(native: &M, s: &Spec) -> Vec<String> {
        let native = native.to_analysis_model();
        let f = &native.fabric;
        let fam = &s.family;
        let mut bad = Vec::new();
        let (rows, racks, computers) = (s.rows(), s.racks, s.computers());
        // Inventory.
        note!(
            bad,
            f.computes.len() == computers,
            format!("computers {}", f.computes.len())
        );
        let tier = |t: &str| f.switches.iter().filter(|d| d.tier == t).count();
        let (leaves, spines) = (rows * fam.leaves_per_row, PLANES * fam.spines_per_plane);
        note!(bad, tier("leaf") == leaves, "leaf count".into());
        note!(bad, tier("spine") == spines, "spine count".into());
        note!(bad, tier("nvlink") == racks * TRAYS, "tray count".into());
        note!(
            bad,
            f.switches.len() == leaves + spines + racks * TRAYS,
            "switch count".into()
        );
        note!(
            bad,
            f.racks.len() == racks + rows + PLANES,
            format!("racks {}", f.racks.len())
        );
        note!(
            bad,
            f.panels.len() == racks + rows,
            format!("panels {}", f.panels.len())
        );
        note!(
            bad,
            f.computes.iter().all(|c| {
                c.height_u == Some(1)
                    && c.num_nics == PLANES as u32
                    && c.ports.len() == PLANES
                    && c.nvlink_ports.len() == GPUS * 8
                    && c.position_3d.is_none()
            }),
            "computer shape".into(),
        );
        let radix = |t: &str, n: usize| {
            f.switches
                .iter()
                .filter(|d| d.tier == t)
                .all(|d| d.ports.len() == n)
        };
        note!(
            bad,
            radix("leaf", fam.leaf_radix) && radix("spine", fam.spine_radix) && radix("nvlink", 64),
            "switch radix".into()
        );
        bad.extend(
            topo::role_violations(f)
                .into_iter()
                .map(|v| format!("role: {v}")),
        );
        // Panels: 32 faces per compute rack; one leaf panel per row of 32 faces per rack of width.
        let compute_panels = f.panels.iter().filter(|p| p.id.contains("/racks[")).count();
        let leaf_panels: Vec<_> = f
            .panels
            .iter()
            .filter(|p| p.id.ends_with("/leaf/panel"))
            .collect();
        note!(
            bad,
            compute_panels == racks
                && f.panels
                    .iter()
                    .filter(|p| p.id.contains("/racks["))
                    .all(|p| p.positions == 32)
                && leaf_panels.len() == rows
                && leaf_panels
                    .iter()
                    .all(|p| p.positions as usize == s.width() * 32),
            "panel sizes".into(),
        );
        bad.extend(
            topo::panel_violations(f)
                .into_iter()
                .map(|v| format!("panel: {v}")),
        );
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
        // Authored layout: computers from U42 down, trays from U34 down, rack panel at U25; leaf
        // rack panel and leaves stacked from the top by the panel height.
        let placed = |path: &str| {
            f.device_rack_placements
                .get(path)
                .map(|p| (p.rack_path.clone(), p.start_u, p.height_u))
        };
        for (row, j, c, _) in computer_ports(s) {
            let want = Some((rack(row, j), 42 - c as u32, 1));
            note!(
                bad,
                placed(&computer(row, j, c)) == want,
                format!("placement of {row}.{j}.{c}")
            );
            let tray = format!("{}/trays[{c}]/unit", rack(row, j));
            note!(
                bad,
                placed(&tray) == Some((rack(row, j), 34 - c as u32, 1)),
                format!("tray {tray}")
            );
            if c == 0 {
                let panel = format!("{}/panel", rack(row, j));
                note!(
                    bad,
                    placed(&panel) == Some((rack(row, j), 25, 2)),
                    format!("panel {panel}")
                );
            }
        }
        let hp = s.leaf_panel_u();
        for row in 0..rows {
            let panel = format!("{}/panel", leaf_rack(row));
            note!(
                bad,
                placed(&panel) == Some((leaf_rack(row), 43 - hp, hp)),
                format!("panel {panel}")
            );
            for l in 0..fam.leaves_per_row {
                let leaf = format!("{}/leaves[{l}]/unit", leaf_rack(row));
                note!(
                    bad,
                    placed(&leaf) == Some((leaf_rack(row), 42 - hp - l as u32, 1)),
                    format!("leaf {leaf}")
                );
            }
        }
        for p in 0..PLANES {
            for u in 0..fam.spines_per_plane {
                let spine = format!("{}/spines[{u}]/unit", spine_rack(p));
                note!(
                    bad,
                    placed(&spine) == Some((spine_rack(p), 42 - u as u32, 1)),
                    format!("spine {spine}")
                );
            }
        }
        // Rack positions: 600 mm pitch along a row, rows 2400 mm apart, the leaf rack one width
        // along, the spine racks beyond the last row.
        let position = |id: &str| {
            f.racks
                .iter()
                .find(|r| r.id == id)
                .and_then(|r| r.position_3d)
                .map(|p| {
                    [
                        (p.x * 1000.0).round() as i64,
                        (p.y * 1000.0).round() as i64,
                        (p.z * 1000.0).round() as i64,
                    ]
                })
        };
        for row in 0..rows {
            for j in 0..s.racks_in_row(row) {
                let want = [(j * 600) as i64, 0, (row * 2400) as i64];
                note!(
                    bad,
                    position(&rack(row, j)) == Some(want),
                    format!("position of rack {row}.{j}")
                );
            }
            let want = [(s.width() * 600) as i64, 0, (row * 2400) as i64];
            note!(
                bad,
                position(&leaf_rack(row)) == Some(want),
                format!("position of leaf rack {row}")
            );
        }
        for p in 0..PLANES {
            let want = [0, 0, ((rows + p) * 2400) as i64];
            note!(
                bad,
                position(&spine_rack(p)) == Some(want),
                format!("position of spine rack {p}")
            );
        }

        // Wiring: every expected link is realized by exactly one duplex-fiber connection.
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
        let links = expected_links(s);
        note!(
            bad,
            actual.len() == links.len(),
            format!("connections {} != {}", actual.len(), links.len())
        );
        let mut claimed = BTreeSet::new();
        let mut unit_ports: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        for link in &links {
            match &link.spine_unit {
                None => match actual.get(&link.ends) {
                    Some((mm, 12, true)) if *mm == link.length_mm => {
                        claimed.insert(link.ends.clone());
                    }
                    other => note!(bad, false, format!("link {:?}: {other:?}", link.ends)),
                },
                Some(unit) => {
                    // The leaf end is exact; the spine end is one port of the expected unit.
                    let hit = actual.iter().find(|(ends, _)| {
                        let (a, b) = (&ends.0, &ends.1);
                        (a == &link.ends.0 && b.starts_with(&format!("{unit}/p")))
                            || (b == &link.ends.0 && a.starts_with(&format!("{unit}/p")))
                    });
                    match hit {
                        Some((ends, (mm, 12, true))) if *mm == link.length_mm => {
                            let spine_end = if ends.0 == link.ends.0 {
                                &ends.1
                            } else {
                                &ends.0
                            };
                            let port: usize =
                                spine_end.rsplit_once("/p").unwrap().1.parse().unwrap();
                            unit_ports.entry(unit.clone()).or_default().insert(port);
                            claimed.insert(ends.clone());
                        }
                        other => note!(bad, false, format!("uplink {:?}: {other:?}", link.ends)),
                    }
                }
            }
        }
        note!(
            bad,
            claimed.len() == actual.len(),
            "a cable that no formula explains".into()
        );
        // The rotating tier fills each spine unit's ports from 0, each exactly once.
        for (unit, ports) in &unit_ports {
            let n = ports.len();
            note!(
                bad,
                ports.iter().copied().eq(0..n),
                format!("spine unit {unit} ports are not packed from 0: {ports:?}")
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
        // Cable chains through the patch panels, with the face numbers the cabling implies.
        let view = match fabric_engine::materialization::materialize(f, Default::default()) {
            Ok(view) => view,
            Err(error) => {
                bad.push(format!("materialization: {error}"));
                return bad;
            }
        };
        let (chain_bad, faces) = topo::chain_analysis(f, &view);
        bad.extend(chain_bad.into_iter().map(|v| format!("chain: {v}")));
        for link in links.iter().filter(|l| !l.faces.is_empty()) {
            let mut got = faces.get(&link.ends).cloned().unwrap_or_default();
            got.sort();
            note!(
                bad,
                got == link.faces,
                format!("faces of {:?}: {got:?}", link.ends)
            );
        }
        note!(
            bad,
            fabric_trust::validate_materialized(f, &view).is_empty(),
            "validate_materialized".into()
        );

        // Reachability domains: one per plane holding that plane's NIC of every computer.
        let want: BTreeSet<BTreeSet<String>> = (0..PLANES)
            .map(|p| {
                computer_ports(s)
                    .into_iter()
                    .map(|(row, j, c, _)| format!("{}/nic{p}", computer(row, j, c)))
                    .collect()
            })
            .collect();
        let got: BTreeSet<BTreeSet<String>> = f
            .required_reachability_domains
            .values()
            .map(|m| m.iter().cloned().collect())
            .collect();
        note!(
            bad,
            got == want && f.required_reachability_domains.len() == PLANES,
            "plane domains".into()
        );

        // NVLink: in each compute rack every GPU has one link to each tray, each tray port once.
        let topology = f.internal_topology.as_ref().unwrap();
        let mut want_links = BTreeSet::new();
        for (row, j, c, _) in computer_ports(s) {
            for v in 0..GPUS * 8 {
                let (gpu, tray) = (v / 8, v % 8);
                want_links.insert(topo::sorted_pair(
                    format!("{}/nvlink_p{v}", computer(row, j, c)),
                    format!("{}/trays[{tray}]/unit/p{}", rack(row, j), c * GPUS + gpu),
                ));
            }
        }
        let mut got_links = BTreeSet::new();
        for l in topology.logical_links.iter() {
            note!(
                bad,
                l.mode.protocol == "nvlink" && l.mode.rate_bps.is_none(),
                "nvlink mode".into()
            );
            note!(
                bad,
                l.physical_intent.map(|i| i.cable_length_mm) == Some(300),
                "nvlink length".into()
            );
            note!(
                bad,
                l.physical_realization
                    == fabric_model::internal_topology::InternalPhysicalRealization::Unknown,
                "nvlink realization".into()
            );
            note!(
                bad,
                f.racks.iter().any(|r| r.id == l.owner_path),
                "nvlink owner".into()
            );
            got_links.insert(topo::sorted_pair(
                l.from_port.to_string(),
                l.to_port.to_string(),
            ));
        }
        note!(
            bad,
            got_links.len() == topology.logical_links.len(),
            "duplicate nvlink".into()
        );
        note!(bad, got_links == want_links, "nvlink wiring".into());
        note!(
            bad,
            topology.instances.len() == computers,
            "gpu instances".into()
        );
        for (row, j, c, _) in computer_ports(s) {
            let owner = computer(row, j, c);
            let Some(instance) = topology.instances.iter().find(|i| i.owner_path == owner) else {
                bad.push(format!("no instance for {owner}"));
                continue;
            };
            note!(
                bad,
                instance.topology.components.len() == GPUS,
                format!("gpus of {owner}")
            );
            let want: BTreeSet<_> = (0..GPUS * 8)
                .map(|v| {
                    (
                        format!("gpus[{}]/chip", v / 8),
                        Some(format!("n{}", v % 8)),
                        format!("{owner}/nvlink_p{v}"),
                    )
                })
                .collect();
            let got: BTreeSet<_> = instance
                .bindings
                .iter()
                .map(|b| {
                    (
                        b.endpoint.component.clone(),
                        b.endpoint.port.clone(),
                        b.fabric_port_path.clone(),
                    )
                })
                .collect();
            note!(bad, got == want, format!("gpu boundaries of {owner}"));
            note!(
                bad,
                f.device_hardware_facts[&owner].configured_gpu_count == Some(GPUS as u64),
                "gpu count fact".into()
            );
        }
        note!(
            bad,
            topology.device_forwarding.len() == racks * TRAYS,
            "tray forwarding".into()
        );

        // Constraints: no isolation, bandwidth or power obligations; link rates and installed
        // optics on every Ethernet port.
        note!(
            bad,
            !native.has_bandwidth_scopes
                && !native.has_isolation_findings
                && !native.has_power_assessments,
            "unexpected constraints".into(),
        );
        let total_configured_cables: usize = native
            .link_configurations
            .iter()
            .map(|c| c.cables as usize)
            .sum();
        note!(
            bad,
            total_configured_cables == view.cables.len()
                && native
                    .link_configurations
                    .iter()
                    .all(|c| c.rate_bps == Some(fam.rate_bps)),
            "link rates".into(),
        );
        let ethernet_ports =
            computers * PLANES + leaves * fam.leaf_radix + spines * fam.spine_radix;
        note!(
            bad,
            f.transceivers.len() == ethernet_ports,
            format!("optics {}", f.transceivers.len())
        );

        // Reachability: the product graph's distances between plane-0 NICs agree with the formula
        // graph (computer - leaf - spine unit), for the leaves that serve plane 0.
        if bad.is_empty() {
            let hosts: Vec<String> = computer_ports(s)
                .into_iter()
                .map(|(row, j, c, _)| format!("{}/nic0", computer(row, j, c)))
                .collect();
            let names: Vec<String> = computer_ports(s)
                .into_iter()
                .map(|(row, j, c, _)| computer(row, j, c))
                .collect();
            let mut edges = Vec::new();
            for (row, j, c, ordinal) in computer_ports(s) {
                let leaf = if fam.two_leaf_halves {
                    (ordinal % 2) * 4
                } else {
                    0
                };
                edges.push((
                    computer(row, j, c),
                    format!("{}/leaves[{leaf}]/unit", leaf_rack(row)),
                ));
            }
            for row in 0..rows {
                for half in 0..if fam.two_leaf_halves { 2 } else { 1 } {
                    let source = if fam.two_leaf_halves {
                        row * 2 + half
                    } else {
                        row
                    };
                    let leaf = half * 4;
                    for k in 0..s.uplinks() {
                        edges.push((
                            format!("{}/leaves[{leaf}]/unit", leaf_rack(row)),
                            format!(
                                "{}/spines[{}]/unit",
                                spine_rack(0),
                                (source + k) % fam.spines_per_plane
                            ),
                        ));
                    }
                }
            }
            let hops = topo::device_hops(&names, &edges);
            bad.extend(topo::distance_violations(f, &hosts, &hops));
        }
        let _ = s.sources();
        bad
    }

    /// Deliberately wrong designs: every one must be flagged by `violations`.
    pub fn mutations_are_rejected<M: IntoAnalysisModel + ?Sized>(native: &M, s: &Spec) {
        let native = native.to_analysis_model();
        assert_eq!(
            violations(&*native, s),
            Vec::<String>::new(),
            "the design itself must pass"
        );
        let reject = |what: &str, change: &dyn Fn(&mut AnalysisModel)| {
            let mut wrong = (*native).clone();
            change(&mut wrong);
            assert!(!violations(&wrong, s).is_empty(), "{what} must be rejected");
        };
        let conns = &native.fabric.connections;
        let nics: Vec<usize> = (0..conns.len())
            .filter(|i| conns[*i].src_path.contains("/nic") || conns[*i].dst_path.contains("/nic"))
            .collect();
        let ups: Vec<usize> = (0..conns.len())
            .filter(|i| {
                conns[*i].src_path.contains("/spines[") || conns[*i].dst_path.contains("/spines[")
            })
            .collect();
        let end = |c: &fabric_model::ConnectionDef, needle: &str| {
            [&c.src_path, &c.dst_path]
                .into_iter()
                .find(|p| p.contains(needle))
                .unwrap()
                .clone()
        };
        let set_end = |c: &mut fabric_model::ConnectionDef, needle: &str, to: String| {
            if c.src_path.contains(needle) {
                c.src_path = to;
            } else {
                c.dst_path = to;
            }
        };
        reject("removed computer link", &|d| {
            d.fabric.connections.remove(nics[0]);
        });
        reject("removed uplink", &|d| {
            d.fabric.connections.remove(ups[0]);
        });
        // Miswired pairs: two computer links trade leaf ends; two uplinks trade spine ends.
        let other = nics
            .iter()
            .copied()
            .find(|i| end(&conns[*i], "/leaves[") != end(&conns[nics[0]], "/leaves["))
            .unwrap();
        reject("swapped computer links", &|d| {
            let (x, y) = (
                end(&d.fabric.connections[nics[0]], "/leaves["),
                end(&d.fabric.connections[other], "/leaves["),
            );
            set_end(&mut d.fabric.connections[nics[0]], "/leaves[", y);
            set_end(&mut d.fabric.connections[other], "/leaves[", x);
        });
        reject("swapped uplink spine ends", &|d| {
            let (a, b) = (ups[0], ups[ups.len() - 1]);
            let (x, y) = (
                end(&d.fabric.connections[a], "/spines["),
                end(&d.fabric.connections[b], "/spines["),
            );
            assert_ne!(x, y);
            set_end(&mut d.fabric.connections[a], "/spines[", y);
            set_end(&mut d.fabric.connections[b], "/spines[", x);
        });
        // Two uplinks on one spine unit trade spine ports: only the exact rotating-tier port
        // formula sees it.
        let unit_of = |c: &fabric_model::ConnectionDef| {
            end(c, "/spines[").rsplit_once('/').unwrap().0.to_owned()
        };
        let (a, b) = ups
            .iter()
            .enumerate()
            .find_map(|(n, a)| {
                ups[n + 1..]
                    .iter()
                    .find(|b| {
                        unit_of(&conns[**b]) == unit_of(&conns[*a])
                            && end(&conns[**b], "/spines[") != end(&conns[*a], "/spines[")
                    })
                    .map(|b| (*a, *b))
            })
            .expect("two uplinks land on one spine unit");
        reject("uplinks swapped on one spine unit", &|d| {
            let (x, y) = (
                end(&d.fabric.connections[a], "/spines["),
                end(&d.fabric.connections[b], "/spines["),
            );
            set_end(&mut d.fabric.connections[a], "/spines[", y);
            set_end(&mut d.fabric.connections[b], "/spines[", x);
        });
        reject("broken cable chain", &|d| {
            d.fabric.connections[nics[0]].segment_cable_ids.pop();
        });
        reject("wrong cable length", &|d| {
            d.fabric.connections[ups[0]].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
        });
        reject("wrong computer port role", &|d| {
            d.fabric.computes[0].ports[0].direction = PortDirection::Fabric;
        });
        reject("a leaf short of a port", &|d| {
            d.fabric
                .switches
                .iter_mut()
                .find(|x| x.tier == "leaf")
                .unwrap()
                .ports
                .pop();
        });
        reject("missing installed optic", &|d| {
            d.fabric.transceivers.pop();
        });
        reject("lost GPU boundary", &|d| {
            d.fabric.internal_topology.as_mut().unwrap().instances[0]
                .bindings
                .pop();
        });
        reject("lost NVSwitch forwarding", &|d| {
            d.fabric
                .internal_topology
                .as_mut()
                .unwrap()
                .device_forwarding
                .pop();
        });
        reject("plane domain missing a member", &|d| {
            d.fabric
                .required_reachability_domains
                .values_mut()
                .next()
                .unwrap()
                .pop();
        });
        reject("wrong link rate", &|d| {
            d.link_configurations[0].rate_bps = Some(100_000_000_000);
        });
        reject("overlapping rack units", &|d| {
            let c = d.fabric.computes[0].path.clone();
            let start = d.fabric.device_rack_placements[&c].start_u;
            let rack = d.fabric.device_rack_placements[&c].rack_path.clone();
            let tray = d
                .fabric
                .device_rack_placements
                .iter()
                .find(|(k, p)| p.rack_path == rack && k.contains("/trays["))
                .unwrap()
                .0
                .clone();
            d.fabric
                .device_rack_placements
                .get_mut(&tray)
                .unwrap()
                .start_u = start;
        });
        // Wrong arity: the design against another population or family radix.
        for wrong in [
            Spec {
                racks: s.racks + 1,
                ..*s
            },
            Spec {
                family: Family {
                    leaf_radix: s.family.leaf_radix / 2,
                    ..s.family
                },
                ..*s
            },
            Spec {
                family: Family {
                    spines_per_plane: s.family.spines_per_plane + 1,
                    ..s.family
                },
                ..*s
            },
        ] {
            assert!(
                !violations(&*native, &wrong).is_empty(),
                "wrong arity {wrong:?} must be rejected"
            );
        }
    }

    /// The shipped design copied beside its libraries with the rack population set.
    pub fn variant(
        example: &str,
        specification: &str,
        libraries: &[&str],
        racks: usize,
    ) -> tempfile::TempDir {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = tempfile::tempdir().unwrap();
        let source = root.join("examples/designs").join(example);
        for file in ["design.v", "design.json", "constraints.tcl"] {
            std::fs::copy(source.join(file), dir.path().join(file)).unwrap();
        }
        std::fs::copy(
            root.join(specification),
            dir.path().join("specifications.json"),
        )
        .unwrap();
        let path = dir.path().join("design.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        std::fs::create_dir(dir.path().join("lib")).unwrap();
        for file in libraries {
            let name = if file.ends_with(".vh") {
                "exact_packing.vh".to_owned()
            } else {
                file.replace('/', "_")
            };
            std::fs::copy(
                root.join("libraries").join(file),
                dir.path().join("lib").join(name),
            )
            .unwrap();
        }
        manifest["library_dirs"] = serde_json::json!(["lib"]);
        manifest["include_dirs"] = serde_json::json!(["lib"]);
        manifest["specifications"] = serde_json::json!(["specifications.json"]);
        manifest["parameters"] = serde_json::json!({"COMPUTE_RACKS": racks});
        std::fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        dir
    }
}
