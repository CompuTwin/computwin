// Analysis of the configured A100 designs: the checks are formulas of the design's own
// parameters (racks, computers per rack, rails, leaf racks per rail) and the product's analyses,
// not a saved expansion (RT-ARCH-809). Include with `include!("support/a100_analysis.rs");` after
// `include!("support/topology_analysis.rs");`.
#[allow(dead_code)]
mod a100 {
    use super::topo;
    macro_rules! note {
        ($bad:ident, $ok:expr, $what:expr $(,)?) => {
            if !$ok {
                $bad.push($what);
            }
        };
    }
    use fabric_model::{CableMedium, PortDirection};
    use std::collections::{BTreeMap, BTreeSet};

    pub const RAILS: usize = 8;
    pub const COMPUTERS_PER_RACK: usize = 4;
    pub const GPUS: usize = 8;
    pub const TRAYS: usize = 8;
    pub const RACK_KW: u64 = 30;

    /// The authored dimensions of one A100 design.
    #[derive(Clone, Copy, Debug)]
    pub struct Spec {
        pub rows: usize,
        pub racks_per_row: usize,
        /// Leaf racks per rail; one rack uses the original unindexed path.
        pub leaf_racks: usize,
        pub indexed_leaf_racks: bool,
        /// Computer-facing ports of each leaf.
        pub active: usize,
        /// Uplinks of each leaf, from leaf port `up_first`.
        pub uplinks: usize,
        pub up_first: usize,
        pub trunk_mm: u64,
        pub uplink_mm: u64,
        /// The authored `RT_MAX_OVERSUBSCRIPTION` numerator (denominator 1).
        pub ratio: u64,
        /// Whether spine ports are offset by `leaf * active` (scaling) or start at 0 (fixed).
        pub spine_offset_by_leaf: bool,
        /// Configured consumption of one compute rack in kW.
        pub rack_kw: u64,
    }

    pub const FIXED_RACKS: Spec = Spec {
        rows: 2,
        racks_per_row: 5,
        leaf_racks: 1,
        indexed_leaf_racks: false,
        active: 40,
        uplinks: 21,
        up_first: 42,
        trunk_mm: 22000,
        uplink_mm: 28000,
        ratio: 2,
        spine_offset_by_leaf: false,
        rack_kw: RACK_KW,
    };

    /// The scaling hall for `racks` racks (rows of `racks_per_row`, `leaf_racks` per rail).
    pub fn scaling(
        racks: usize,
        racks_per_row: usize,
        leaf_racks: usize,
        trunk_mm: u64,
        rack_kw: u64,
    ) -> Spec {
        Spec {
            rows: racks / racks_per_row,
            racks_per_row,
            leaf_racks,
            indexed_leaf_racks: true,
            active: racks * COMPUTERS_PER_RACK / leaf_racks,
            uplinks: racks * COMPUTERS_PER_RACK / leaf_racks,
            up_first: 32,
            trunk_mm,
            uplink_mm: 24000,
            ratio: 1,
            spine_offset_by_leaf: true,
            rack_kw,
        }
    }

    impl Spec {
        pub fn racks(&self) -> usize {
            self.rows * self.racks_per_row
        }
        pub fn computers(&self) -> usize {
            self.racks() * COMPUTERS_PER_RACK
        }
        pub fn leaves(&self) -> usize {
            RAILS * self.leaf_racks
        }
    }

    fn rack_path(s: &Spec, r: usize) -> String {
        format!(
            "DC/HALL/rows[{}]/row/racks[{}]/rack",
            r / s.racks_per_row,
            r % s.racks_per_row
        )
    }
    fn computer_path(s: &Spec, g: usize) -> String {
        format!(
            "{}/computers[{}]/unit",
            rack_path(s, g / COMPUTERS_PER_RACK),
            g % COMPUTERS_PER_RACK
        )
    }
    fn leaf_rack_path(s: &Spec, p: usize, l: usize) -> String {
        if s.indexed_leaf_racks {
            format!("DC/HALL/leaf_row/planes[{p}]/plane/racks[{l}]/rack")
        } else {
            format!("DC/HALL/leaf_row/planes[{p}]/plane/rack")
        }
    }
    fn spine_path(p: usize) -> String {
        format!("DC/HALL/planes[{p}]/plane/spine_row/rack/spine")
    }

    /// The decimal-string ordering the cabling uses: the position of `value` among the numbers
    /// `first + step * i` (`i < count`) sorted as decimal strings.
    pub fn lexical_rank(value: usize, first: usize, step: usize, count: usize) -> usize {
        let text = value.to_string();
        (0..count)
            .filter(|i| (first + step * i).to_string() < text)
            .count()
    }

    /// One expected cabled link: endpoints, length (mm) and the panel faces along its chain.
    pub struct Link {
        pub ends: (String, String),
        pub length_mm: u64,
        pub faces: Vec<String>,
    }

    pub fn expected_links(s: &Spec) -> Vec<Link> {
        let mut links = Vec::new();
        for g in 0..s.computers() {
            let (l, i) = (g % s.leaf_racks, g / s.leaf_racks);
            let rack = g / COMPUTERS_PER_RACK;
            for p in 0..RAILS {
                let nic = format!("{}/nic{p}", computer_path(s, g));
                let leaf_rack = leaf_rack_path(s, p, l);
                let leaf_port = format!("{leaf_rack}/leaf/p{i}");
                // Computer-side faces: plane `p` owns four faces ranked among the rack's four
                // global computer ordinals; the leaf side ranks the leaf's own ordinals.
                let face_c = p * COMPUTERS_PER_RACK
                    + lexical_rank(g, rack * COMPUTERS_PER_RACK, 1, COMPUTERS_PER_RACK);
                let face_l = lexical_rank(g, l, s.leaf_racks, s.active);
                let mut faces = vec![
                    format!("{}/panel/b{face_c}", rack_path(s, rack)),
                    format!("{}/panel/f{face_c}", rack_path(s, rack)),
                    format!("{leaf_rack}/panel/b{face_l}"),
                    format!("{leaf_rack}/panel/f{face_l}"),
                ];
                faces.sort();
                links.push(Link {
                    ends: topo::sorted_pair(nic, leaf_port),
                    length_mm: s.trunk_mm + 2000,
                    faces,
                });
            }
        }
        for p in 0..RAILS {
            for l in 0..s.leaf_racks {
                for u in 0..s.uplinks {
                    let spine_port = if s.spine_offset_by_leaf {
                        l * s.active + u
                    } else {
                        u
                    };
                    links.push(Link {
                        ends: topo::sorted_pair(
                            format!("{}/leaf/p{}", leaf_rack_path(s, p, l), s.up_first + u),
                            format!("{}/p{spine_port}", spine_path(p)),
                        ),
                        length_mm: s.uplink_mm,
                        faces: Vec::new(),
                    });
                }
            }
        }
        links
    }

    /// Extracted analytical view of a stored A100 physical snapshot for structural and mutation checks.
    #[derive(Clone)]
    pub struct AnalysisModel {
        pub fabric: fabric_model::FabricDef,
        pub bandwidth_constraints: fabric_engine::verilog_bandwidth::BandwidthConstraints,
        pub constraints: fabric_verilog::constraints::ConstraintSet,
        pub link_configurations: Vec<fabric_engine::term_graph::ConfiguredClass>,
        pub rack_power: BTreeMap<String, Option<u64>>,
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
            use fabric_model::normalized::TermKey;
            use fabric_verilog::identity::{cell_segments, HierarchyPath};

            let view = stored.flat_view().expect("flat view");
            let mut rack_power = BTreeMap::new();
            for (path, binding_id) in &view.components {
                let power = view
                    .component_bindings
                    .get(binding_id)
                    .and_then(|b| b.get("facts"))
                    .and_then(|f| f.get("power"))
                    .and_then(|p| p.get("value"))
                    .and_then(|v| v.as_u64());
                rack_power.insert(path.clone(), power);
            }
            let mut constraints = stored
                .constraint_declarations()
                .expect("constraint declarations")
                .unwrap_or_else(|| {
                    serde_json::from_value(serde_json::json!({
                        "encoding": "computwin.constraints.v1",
                        "source_documents": [],
                        "obligations": []
                    }))
                    .unwrap()
                });
            let mut bandwidth_constraints =
                fabric_engine::verilog_bandwidth::BandwidthConstraints::default();
            if let Some(bw_val) =
                fabric_engine::term_graph::producer_fact(stored, "bandwidth_constraints")
                    .expect("bandwidth_constraints fact")
            {
                if let Some(items) = bw_val.as_array() {
                    let join_path = |prefix: &str, rel: &str| {
                        if prefix.is_empty() {
                            rel.to_owned()
                        } else if rel.is_empty() {
                            prefix.to_owned()
                        } else {
                            format!("{prefix}/{rel}")
                        }
                    };
                    for item in items {
                        let owner = TermKey(item["term"].as_u64().unwrap() as u32);
                        let capture: fabric_engine::build::bandwidth::Capture =
                            serde_json::from_value(item["fact"].clone()).unwrap();
                        for ordinal in 0u128.. {
                            let Some(path) = stored.model.family_path_at(owner, ordinal).unwrap()
                            else {
                                break;
                            };
                            let mut prefix = HierarchyPath::default();
                            let mut term = stored.model.root;
                            for index in stored.model.chain_of_path(&path).unwrap() {
                                let cell = &stored.model.cells_of(term)[index as usize];
                                prefix.0.extend(cell_segments(&cell.name).unwrap());
                                term = cell.child;
                            }
                            for (sel, scope) in &capture.membership.scopes {
                                bandwidth_constraints
                                    .scopes
                                    .insert(join_path(&path, sel), prefix.joined(&scope.0));
                            }
                            for (sel, pin) in &capture.membership.pins {
                                let mut placed = pin.clone();
                                placed.owner = prefix.joined(&pin.owner.0);
                                bandwidth_constraints
                                    .pins
                                    .insert(join_path(&path, sel), placed);
                            }
                            for clause in &capture.clauses {
                                let mut placed = clause.clone();
                                placed.target = join_path(&path, &placed.target);
                                constraints.obligations.push(placed);
                            }
                        }
                    }
                } else {
                    bandwidth_constraints = serde_json::from_value(bw_val).unwrap();
                }
            }
            let link_configurations =
                fabric_engine::term_graph::link_configurations(stored).expect("link configs");
            Self {
                fabric: view.fabric,
                bandwidth_constraints,
                constraints,
                link_configurations,
                rack_power,
            }
        }
    }

    /// Every violation of the A100 structure the spec requires, using the product's analyses on
    /// the compiled design. Empty means the design is right.
    pub fn violations<M: IntoAnalysisModel + ?Sized>(native: &M, s: &Spec) -> Vec<String> {
        let native = native.to_analysis_model();
        let f = &native.fabric;
        let mut bad = Vec::new();
        let (racks, computers) = (s.racks(), s.computers());
        // Inventory.
        note!(
            bad,
            f.computes.len() == computers,
            format!("computers {}", f.computes.len())
        );
        let tier = |t: &str| f.switches.iter().filter(|d| d.tier == t).count();
        note!(bad, tier("leaf") == s.leaves(), "leaf count".into());
        note!(bad, tier("spine") == RAILS, "spine count".into());
        note!(
            bad,
            tier("nvlink") == racks * TRAYS,
            "nvlink tray count".into()
        );
        note!(
            bad,
            f.switches.len() == s.leaves() + RAILS + racks * TRAYS,
            "switch count".into()
        );
        note!(
            bad,
            f.racks.len() == racks + s.leaves() + RAILS,
            format!("racks {}", f.racks.len())
        );
        note!(
            bad,
            f.panels.len() == racks + s.leaves(),
            format!("panels {}", f.panels.len())
        );
        note!(
            bad,
            f.computes.iter().all(|c| {
                c.height_u == Some(6)
                    && c.num_nics == RAILS as u32
                    && c.ports.len() == RAILS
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
            radix("leaf", 64) && radix("spine", 64) && radix("nvlink", 32),
            "switch radix".into()
        );
        bad.extend(
            topo::role_violations(f)
                .into_iter()
                .map(|v| format!("role: {v}")),
        );
        // Panels: one per compute rack (rails * computers faces) and one per leaf rack.
        let compute_panels = f
            .panels
            .iter()
            .filter(|p| p.positions == (RAILS * COMPUTERS_PER_RACK) as u32)
            .count();
        note!(
            bad,
            f.panels
                .iter()
                .filter(|p| p.positions == s.active as u32)
                .count()
                >= s.leaves()
                && (compute_panels == racks || s.active == RAILS * COMPUTERS_PER_RACK),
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
        // Authored rack layout: computers and trays at their bottom-up units.
        for g in 0..computers {
            let c = computer_path(s, g);
            let want = 37 - 6 * (g % COMPUTERS_PER_RACK) as u32;
            let got = f
                .device_rack_placements
                .get(&c)
                .map(|p| (p.rack_path.clone(), p.start_u, p.height_u));
            note!(
                bad,
                got == Some((rack_path(s, g / COMPUTERS_PER_RACK), want, 6)),
                format!("placement of {c}: {got:?}")
            );
        }
        for r in 0..racks {
            for t in 0..TRAYS {
                let tray = format!("{}/trays[{t}]/unit", rack_path(s, r));
                let got = f
                    .device_rack_placements
                    .get(&tray)
                    .map(|p| (p.start_u, p.height_u));
                note!(
                    bad,
                    got == Some((18 - t as u32, 1)),
                    format!("placement of {tray}: {got:?}")
                );
            }
        }
        // Rack positions: compute racks on a 600 mm pitch per row, rows 2400 mm apart.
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
        for r in 0..racks {
            let want = [
                (r % s.racks_per_row) as i64 * 600,
                0,
                (r / s.racks_per_row) as i64 * 2400,
            ];
            note!(
                bad,
                position(&rack_path(s, r)) == Some(want),
                format!("position of rack {r}")
            );
        }
        for p in 0..RAILS {
            for l in 0..s.leaf_racks {
                let want = [((p * s.leaf_racks + l) * 600) as i64, 0, 4800];
                note!(
                    bad,
                    position(&leaf_rack_path(s, p, l)) == Some(want),
                    format!("position of leaf rack {p}.{l}")
                );
            }
            let want = [0, 0, (7200 + p * 2400) as i64];
            note!(
                bad,
                position(&format!("DC/HALL/planes[{p}]/plane/spine_row/rack")) == Some(want),
                format!("spine rack {p}")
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
        for link in &links {
            match actual.get(&link.ends) {
                Some((mm, 12, true)) if *mm == link.length_mm => {}
                other => note!(bad, false, format!("link {:?}: {other:?}", link.ends)),
            }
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
        for link in &links {
            if link.faces.is_empty() {
                continue;
            }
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
            "validate_materialized".into(),
        );

        // Reachability domains: one per rail holding that rail's NIC of every computer.
        let want: BTreeSet<BTreeSet<String>> = (0..RAILS)
            .map(|p| {
                (0..computers)
                    .map(|g| format!("{}/nic{p}", computer_path(s, g)))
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
            got == want && f.required_reachability_domains.len() == RAILS,
            "rail domains".into()
        );

        // NVLink: inside a compute rack every GPU has one link to each tray, every tray port once.
        let topology = f.internal_topology.as_ref().unwrap();
        let mut want_links = BTreeSet::new();
        for r in 0..racks {
            for c in 0..COMPUTERS_PER_RACK {
                for v in 0..GPUS * 8 {
                    let (gpu, tray) = (v / 8, v % 8);
                    want_links.insert(topo::sorted_pair(
                        format!("{}/computers[{c}]/unit/nvlink_p{v}", rack_path(s, r)),
                        format!("{}/trays[{tray}]/unit/p{}", rack_path(s, r), c * GPUS + gpu),
                    ));
                }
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
                l.physical_intent.map(|i| i.cable_length_mm) == Some(1500),
                "nvlink length".into()
            );
            note!(
                bad,
                l.physical_realization
                    == fabric_model::internal_topology::InternalPhysicalRealization::Unknown,
                "nvlink realization".into(),
            );
            note!(
                bad,
                l.owner_path
                    == l.from_port
                        .to_string()
                        .rsplit_once("/computers[")
                        .unwrap()
                        .0,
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
        for g in 0..computers {
            let owner = computer_path(s, g);
            let Some(instance) = topology.instances.iter().find(|i| i.owner_path == owner) else {
                note!(bad, false, format!("no instance for {owner}"));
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
            for gpu in 0..GPUS {
                let path = format!("{owner}/gpus[{gpu}]/chip");
                note!(
                    bad,
                    f.graph_hierarchy.iter().any(|n| {
                        n.path == path
                            && n.kind == fabric_model::schema::NodeKind::Gpu
                            && n.parent_path.as_deref() == Some(owner.as_str())
                    }),
                    format!("hierarchy of {path}"),
                );
            }
        }
        note!(
            bad,
            topology.device_forwarding.len() == racks * TRAYS,
            "tray forwarding".into()
        );

        // Constraints: each leaf is a bandwidth scope over exactly its cabled ports, at no more
        // than the authored oversubscription; isolation is per leaf destination and per rail group.
        note!(
            bad,
            native.bandwidth_constraints.scopes.len() == s.leaves(),
            "bandwidth scopes".into()
        );
        let want_pins: BTreeSet<String> = (0..RAILS)
            .flat_map(|p| (0..s.leaf_racks).map(move |l| (p, l)))
            .flat_map(|(p, l)| {
                let leaf = format!("{}/leaf", leaf_rack_path(s, p, l));
                (0..s.active)
                    .chain(s.up_first..s.up_first + s.uplinks)
                    .map(move |n| format!("{leaf}/p{n}"))
            })
            .collect();
        let got_pins: BTreeSet<String> = native
            .bandwidth_constraints
            .pins
            .values()
            .map(|p| format!("{}/{}", p.owner.canonical(), p.terminal))
            .collect();
        note!(bad, got_pins == want_pins, "bandwidth pins".into());
        note!(
            bad,
            s.active as u64 <= s.ratio * s.uplinks as u64,
            "leaf oversubscription exceeds its bound".into()
        );
        let ratios: Vec<_> = native
            .constraints
            .obligations
            .iter()
            .filter(|c| c.property.name() == "RT_MAX_OVERSUBSCRIPTION")
            .map(|c| serde_json::to_value(&c.value).unwrap())
            .collect();
        note!(
            bad,
            ratios.len() == s.leaves()
                && ratios
                    .iter()
                    .all(|v| *v == serde_json::json!({"numerator": s.ratio, "denominator": 1})),
            "oversubscription obligations".into(),
        );
        let plane_targets: BTreeSet<String> = native
            .constraints
            .obligations
            .iter()
            .filter(|c| c.property.name() == "RT_PLANE_FROM_DOMAIN")
            .map(|c| c.target.clone())
            .collect();
        note!(
            bad,
            plane_targets
                == (0..RAILS)
                    .map(|p| format!("rail{p}"))
                    .collect::<BTreeSet<_>>(),
            "rail planes".into(),
        );
        let contracts: BTreeSet<String> = native
            .constraints
            .obligations
            .iter()
            .filter(|c| c.property.name() == "RT_CONTRACT_PLANES")
            .map(|c| c.target.clone())
            .collect();
        note!(
            bad,
            contracts == BTreeSet::from(["independent_rails".to_string()]),
            "plane contracts".into(),
        );
        // Link rates and installed optics: 200G on every cable; one optic per Ethernet port.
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
                    .all(|c| c.rate_bps == Some(200_000_000_000)),
            "link rates".into(),
        );
        let ethernet_ports = computers * RAILS + (s.leaves() + RAILS) * 64;
        note!(
            bad,
            f.transceivers.len() == ethernet_ports,
            format!("optics {}", f.transceivers.len())
        );
        // Power: every compute rack carries the configured 30 kW.
        for r in 0..racks {
            let rack = rack_path(s, r);
            let power = native.rack_power.get(&rack).copied().flatten();
            note!(
                bad,
                power == Some(s.rack_kw * 1_000_000),
                format!("power of {rack}: {power:?}")
            );
        }
        // Reachability: the product graph's distances between rail-0 NICs agree with the formula
        // graph (computer - leaf - spine per rail).
        let hosts: Vec<String> = (0..computers)
            .map(|g| format!("{}/nic0", computer_path(s, g)))
            .collect();
        let mut edges = Vec::new();
        for g in 0..computers {
            edges.push((
                computer_path(s, g),
                format!("{}/leaf", leaf_rack_path(s, 0, g % s.leaf_racks)),
            ));
        }
        for l in 0..s.leaf_racks {
            edges.push((format!("{}/leaf", leaf_rack_path(s, 0, l)), spine_path(0)));
        }
        let names: Vec<String> = (0..computers).map(|g| computer_path(s, g)).collect();
        let hops = topo::device_hops(&names, &edges);
        // The graph only holds cabled ports, so the distance comparison needs a consistent wiring.
        if bad.is_empty() {
            bad.extend(topo::distance_violations(f, &hosts, &hops));
        }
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
        let host = native
            .fabric
            .connections
            .iter()
            .position(|c| c.src_path.contains("/nic") || c.dst_path.contains("/nic"))
            .unwrap();
        let uplink = native
            .fabric
            .connections
            .iter()
            .position(|c| c.src_path.contains("/spine/") || c.dst_path.contains("/spine/"))
            .unwrap();
        reject("removed computer link", &|d| {
            d.fabric.connections.remove(host);
        });
        reject("removed uplink", &|d| {
            d.fabric.connections.remove(uplink);
        });
        // A miswired pair: two computer links of one computer trade leaf ends across rails.
        let nics: Vec<usize> = native
            .fabric
            .connections
            .iter()
            .enumerate()
            .filter(|(_, c)| c.src_path.contains("/nic") || c.dst_path.contains("/nic"))
            .map(|(i, _)| i)
            .collect();
        let swap = |d: &mut AnalysisModel, a: usize, b: usize| {
            let (a_leaf, b_leaf) = (
                leaf_end(&d.fabric.connections[a]),
                leaf_end(&d.fabric.connections[b]),
            );
            set_leaf_end(&mut d.fabric.connections[a], b_leaf);
            set_leaf_end(&mut d.fabric.connections[b], a_leaf);
        };
        let other_rail = nics
            .iter()
            .copied()
            .find(|i| {
                leaf_rail(&native.fabric.connections[*i])
                    != leaf_rail(&native.fabric.connections[nics[0]])
            })
            .unwrap();
        reject("cross-rail swapped computer links", &|d| {
            swap(d, nics[0], other_rail)
        });
        let same_rail_other_leaf = nics.iter().copied().find(|i| {
            leaf_end(&native.fabric.connections[*i])
                .split("/leaf/")
                .next()
                != leaf_end(&native.fabric.connections[nics[0]])
                    .split("/leaf/")
                    .next()
                && leaf_rail(&native.fabric.connections[*i])
                    == leaf_rail(&native.fabric.connections[nics[0]])
        });
        if let Some(i) = same_rail_other_leaf {
            reject("swapped leaf ports of one rail", &|d| swap(d, nics[0], i));
        }
        let ups: Vec<usize> = native
            .fabric
            .connections
            .iter()
            .enumerate()
            .filter(|(_, c)| c.src_path.contains("/spine/") || c.dst_path.contains("/spine/"))
            .map(|(i, _)| i)
            .collect();
        reject("swapped uplink spine ports", &|d| {
            let (a, b) = (ups[0], ups[ups.len() / 2]);
            let (x, y) = (
                spine_end(&d.fabric.connections[a]),
                spine_end(&d.fabric.connections[b]),
            );
            set_spine_end(&mut d.fabric.connections[a], y);
            set_spine_end(&mut d.fabric.connections[b], x);
        });
        reject("broken cable chain", &|d| {
            d.fabric.connections[host].segment_cable_ids.pop();
        });
        reject("wrong cable length", &|d| {
            d.fabric.connections[host].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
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
        reject("rail domain missing a member", &|d| {
            d.fabric
                .required_reachability_domains
                .values_mut()
                .next()
                .unwrap()
                .pop();
        });
        reject("lost bandwidth pin", &|d| {
            let key = d.bandwidth_constraints.pins.keys().next().unwrap().clone();
            d.bandwidth_constraints.pins.remove(&key);
        });
        reject("lost rail plane", &|d| {
            let i = d
                .constraints
                .obligations
                .iter()
                .position(|c| c.property.name() == "RT_PLANE_FROM_DOMAIN")
                .unwrap();
            d.constraints.obligations.remove(i);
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
        // Wrong arity: the same design against a spec with another leaf radix, rack count,
        // leaf-rack count or oversubscription bound.
        for wrong in [
            Spec {
                active: s.active + 1,
                ..*s
            },
            Spec {
                rows: s.rows + 1,
                ..*s
            },
            Spec {
                uplinks: s.uplinks - 1,
                ..*s
            },
            Spec {
                ratio: s.ratio + 1,
                ..*s
            },
        ] {
            assert!(
                !violations(&*native, &wrong).is_empty(),
                "wrong arity {wrong:?} must be rejected"
            );
        }
    }

    fn leaf_end(c: &fabric_model::ConnectionDef) -> String {
        [&c.src_path, &c.dst_path]
            .into_iter()
            .find(|p| p.contains("/leaf/"))
            .unwrap()
            .clone()
    }
    fn set_leaf_end(c: &mut fabric_model::ConnectionDef, to: String) {
        if c.src_path.contains("/leaf/") {
            c.src_path = to;
        } else {
            c.dst_path = to;
        }
    }
    fn spine_end(c: &fabric_model::ConnectionDef) -> String {
        [&c.src_path, &c.dst_path]
            .into_iter()
            .find(|p| p.contains("/spine/"))
            .unwrap()
            .clone()
    }
    fn set_spine_end(c: &mut fabric_model::ConnectionDef, to: String) {
        if c.src_path.contains("/spine/") {
            c.src_path = to;
        } else {
            c.dst_path = to;
        }
    }
    fn leaf_rail(c: &fabric_model::ConnectionDef) -> String {
        leaf_end(c).split("/plane/").next().unwrap().to_owned()
    }
}
