//! The flat oracle of the named-200MW halls (RT-ARCH-814 step 7c): the analyses of a built
//! `FabricDef` against the formulas of `Hs`, moved unchanged out of `verilog_hyperscale_source.rs`
//! so the term-oracle proof can run both. Include as `#[path] mod flat;` after the formulas.
#![allow(dead_code, private_interfaces)]
use super::formulas::*;
use super::*;

/// The racks a check visits, by the indices of the formulas: compute racks `(row, rack)`, leaf
/// racks `(row, plane, leaf)` and spine racks `(plane, spine)`.
#[derive(Clone, Debug, Default)]
pub struct Racks {
    pub compute: Vec<(usize, usize)>,
    pub leaf: Vec<(usize, usize, usize)>,
    pub spine: Vec<(usize, usize)>,
}

impl Racks {
    /// Every rack of the hall.
    pub fn all(h: &Hs) -> Racks {
        let mut racks = Racks::default();
        for r in 0..h.rows {
            for k in 0..h.racks {
                racks.compute.push((r, k));
            }
            for p in 0..h.nics {
                for l in 0..h.leaf_racks {
                    racks.leaf.push((r, p, l));
                }
            }
        }
        for p in 0..h.nics {
            for s in 0..h.spines {
                racks.spine.push((p, s));
            }
        }
        racks
    }

    /// The racks of the hall at or under the placement path `at`.
    pub fn under(h: &Hs, at: &str) -> Racks {
        let inside = |path: String| path == at || fabric_engine::build::unit::under(at, &path);
        let all = Racks::all(h);
        Racks {
            compute: all
                .compute
                .into_iter()
                .filter(|&(r, k)| inside(h.rack(r, k)))
                .collect(),
            leaf: all
                .leaf
                .into_iter()
                .filter(|&(r, p, l)| inside(h.leaf_rack(r, p, l)))
                .collect(),
            spine: all
                .spine
                .into_iter()
                .filter(|&(p, s)| inside(h.spine_rack(p, s)))
                .collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.compute.len() + self.leaf.len() + self.spine.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The NVLink incidences (the compute port and the NVSwitch tray port of each), the GPU-owned
/// boundaries and the NVSwitch forwarding of every compute rack, from the formulas.
pub fn nvlink_violations(f: &FabricDef, h: &Hs) -> Vec<String> {
    nvlink_violations_over(f, h, &Racks::all(h).compute)
}

/// [`nvlink_violations`] over the compute racks `racks` of a model that holds exactly them (the
/// whole hall, or a unit): the totals are those of the racks visited.
pub fn nvlink_violations_over(f: &FabricDef, h: &Hs, racks: &[(usize, usize)]) -> Vec<String> {
    let mut bad = Vec::new();
    let Some(topology) = f.internal_topology.as_ref() else {
        return vec!["no internal topology".into()];
    };
    let mut want = BTreeSet::new();
    for &(r, k) in racks {
        for t in 0..TRAYS {
            for v in 0..GPUS * LINKS_PER_GPU {
                let mut ends = [
                    format!("{}/nvlink_p{v}", h.computer(r, k, t)),
                    format!("{}/p{}", h.tray(r, k, v % 8), t * GPUS + v / 8),
                ];
                ends.sort();
                want.insert(ends);
            }
        }
    }
    let got: BTreeSet<[String; 2]> = topology
        .logical_links
        .iter()
        .map(|l| {
            let mut e = [l.from_port.to_string(), l.to_port.to_string()];
            e.sort();
            e
        })
        .collect();
    if got.len() != topology.logical_links.len() {
        bad.push("an NVLink incidence appears twice".into());
    }
    if got != want {
        let missing = want.difference(&got).next();
        let extra = got.difference(&want).next();
        bad.push(format!(
            "NVLink incidence: {} of {}; first missing {missing:?}, first extra {extra:?}",
            got.len(),
            want.len()
        ));
    }
    for l in &topology.logical_links {
        let ok = l.physical_realization
            == fabric_model::internal_topology::InternalPhysicalRealization::Unknown
            && l.physical_intent.is_some_and(|i| i.cable_length_mm == 300)
            && l.mode.protocol == "nvlink"
            && l.mode.rate_bps.is_none()
            && l.mode.lanes.is_none();
        if !ok {
            bad.push("NVLink link facts".into());
            break;
        }
    }
    if topology.instances.len() != racks.len() * TRAYS {
        bad.push(format!("topology instances {}", topology.instances.len()));
    }
    // Each computer's GPU-owned boundaries: GPU `v / 8` port `n{v % 8}` is fabric port nvlink_p{v}.
    let instances: HashMap<&str, _> = topology
        .instances
        .iter()
        .map(|i| (i.owner_path.as_str(), i))
        .collect();
    for &(r, k) in racks {
        for t in 0..TRAYS {
            let owner = h.computer(r, k, t);
            let Some(instance) = instances.get(owner.as_str()) else {
                bad.push(format!("no topology instance for {owner}"));
                continue;
            };
            let wanted: BTreeSet<_> = (0..GPUS * LINKS_PER_GPU)
                .map(|v| {
                    (
                        format!("gpus[{}]/chip", v / LINKS_PER_GPU),
                        Some(format!("n{}", v % LINKS_PER_GPU)),
                        format!("{owner}/nvlink_p{v}"),
                    )
                })
                .collect();
            let actual: BTreeSet<_> = instance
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
            if actual != wanted || instance.topology.components.len() != GPUS {
                bad.push(format!("GPU-owned boundaries at {owner}"));
            }
        }
    }
    if topology.device_forwarding.len() != racks.len() * TRAYS {
        bad.push(format!(
            "NVSwitch forwarding {}",
            topology.device_forwarding.len()
        ));
    }
    let switches: HashMap<&str, _> = f.switches.iter().map(|s| (s.path.as_str(), s)).collect();
    for forwarding in &topology.device_forwarding {
        match switches.get(forwarding.owner_path.as_str()) {
            Some(s)
                if s.tier == "nvlink"
                    && forwarding
                        .port_modes
                        .keys()
                        .cloned()
                        .collect::<BTreeSet<_>>()
                        == s.ports.iter().map(|p| p.path.clone()).collect() => {}
            _ => bad.push(format!("NVSwitch forwarding at {}", forwarding.owner_path)),
        }
    }
    bad
}

/// Computers, racks, placements, transceivers, hierarchy and constraint transfer of one hall.
pub fn inventory_violations(f: &FabricDef, h: &Hs) -> Vec<String> {
    let racks = Racks::all(h);
    let mut bad = compute_inventory(f, h, &racks.compute);
    bad.extend(rack_positions(f, h));
    bad.extend(switch_elevations(f, h, &racks.leaf, &racks.spine));
    bad.extend(bound_transceiver_violations(f));
    bad.extend(optics_violations(&optics_classes(f)));
    bad.extend(hierarchy_violations(f));
    bad.extend(plane_scope_violations(f, h));
    bad
}

/// The computers of the compute racks `racks`: computer facts, the elevations of the trays and
/// NVSwitch trays, the panel unit. Reads the rows of the devices of those racks only.
pub fn compute_inventory(f: &FabricDef, h: &Hs, racks: &[(usize, usize)]) -> Vec<String> {
    let mut bad = Vec::new();
    for &(r, k) in racks {
        for t in 0..TRAYS {
            let c = h.computer(r, k, t);
            let device = f.computes.iter().find(|d| d.path == c);
            let Some(d) = device else {
                bad.push(format!("no computer {c}"));
                continue;
            };
            let ok = d.num_nics as usize == h.nics
                && d.ports.len() == h.nics
                && d.nvlink_ports.len() == GPUS * LINKS_PER_GPU
                && d.num_nvlink_ports as usize == GPUS * LINKS_PER_GPU
                && d.position_3d.is_none()
                && d.part.is_none()
                && f.device_hardware_facts
                    .get(&c)
                    .and_then(|x| x.configured_gpu_count)
                    == Some(GPUS as u64);
            if !ok {
                bad.push(format!("computer facts of {c}"));
            }
            // Authored elevations: tray t at U48-t, NVSwitch tray s at U40-s.
            let want = |path: &str, start: u32| {
                f.device_rack_placements
                    .get(path)
                    .map(|p| (p.rack_path.clone(), p.start_u))
                    == Some((h.rack(r, k), start))
            };
            if !want(&c, 48 - t as u32) || !want(&h.tray(r, k, t), 40 - t as u32) {
                bad.push(format!("elevation in {}", h.rack(r, k)));
            }
            let panel = format!("{}/panel", h.rack(r, k));
            match (h.panel_u, f.device_rack_placements.get(&panel)) {
                (Some(u), Some(p)) if p.start_u == u => {}
                (None, None) => {}
                (want, got) => {
                    bad.push(format!("panel unit of {panel}: want {want:?}, got {got:?}"))
                }
            }
        }
    }
    bad
}

/// Racks sit at the authored pitch: 0.6 m along a row, 2.4 m between rows; leaf racks continue
/// each row after its compute racks, and each plane's spine row follows the compute rows. Reads the
/// frames of the racks, which a unit does not hold.
pub fn rack_positions(f: &FabricDef, h: &Hs) -> Vec<String> {
    let mut bad = Vec::new();
    let at = |id: &str, x: usize, z: usize| {
        f.racks
            .iter()
            .find(|r| r.id == id)
            .and_then(|r| r.position_3d)
            .is_some_and(|p| {
                (p.x - x as f64 * 0.6).abs() < 1e-9
                    && p.y.abs() < 1e-9
                    && (p.z - z as f64 * 2.4).abs() < 1e-9
            })
    };
    for r in 0..h.rows {
        for k in 0..h.racks {
            if !at(&h.rack(r, k), k, r) {
                bad.push(format!("position of {}", h.rack(r, k)));
            }
        }
        for p in 0..h.nics {
            for l in 0..h.leaf_racks {
                if !at(&h.leaf_rack(r, p, l), h.racks + p * h.leaf_racks + l, r) {
                    bad.push(format!("position of {}", h.leaf_rack(r, p, l)));
                }
            }
        }
    }
    for p in 0..h.nics {
        for s in 0..h.spines {
            if !at(&h.spine_rack(p, s), s, h.rows + p) {
                bad.push(format!("position of {}", h.spine_rack(p, s)));
            }
        }
    }
    bad
}

/// Every leaf and spine rack holds its switch at the authored unit; panels are 2U above leaves.
pub fn switch_elevations(
    f: &FabricDef,
    h: &Hs,
    leaf: &[(usize, usize, usize)],
    spine: &[(usize, usize)],
) -> Vec<String> {
    let mut bad = Vec::new();
    for &(r, p, l) in leaf {
        let rack = h.leaf_rack(r, p, l);
        let at = |what: &str| {
            f.device_rack_placements
                .get(&format!("{rack}/{what}"))
                .map(|x| x.start_u)
        };
        if at("leaf") != Some(46) || at("panel") != Some(47) {
            bad.push(format!("elevation in {rack}"));
        }
    }
    for &(p, sp) in spine {
        let spine = format!("{}/spine", h.spine_rack(p, sp));
        if f.device_rack_placements.get(&spine).map(|x| x.start_u) != Some(48) {
            bad.push(format!("elevation of {spine}"));
        }
    }
    bad
}

/// One transceiver per NIC, leaf and spine port; none on the NVLink trays.
pub fn bound_transceiver_violations(f: &FabricDef) -> Vec<String> {
    let mut bad = Vec::new();
    let ports: BTreeSet<&str> = f
        .computes
        .iter()
        .flat_map(|d| d.ports.iter().map(|p| p.path.as_str()))
        .chain(
            f.switches
                .iter()
                .filter(|s| s.tier != "nvlink")
                .flat_map(|s| s.ports.iter().map(|p| p.path.as_str())),
        )
        .collect();
    let bound: Vec<&str> = f
        .transceivers
        .iter()
        .map(|t| t.bind_port.as_str())
        .collect();
    if bound.len() != ports.len() || bound.iter().copied().collect::<BTreeSet<_>>() != ports {
        bad.push(format!(
            "transceivers {} for {} ports",
            bound.len(),
            ports.len()
        ));
    }
    bad
}

/// The catalog references of the installed optics of each device class (computer NIC, leaf,
/// spine) of a model.
pub fn optics_classes(f: &FabricDef) -> BTreeMap<String, BTreeSet<Option<String>>> {
    let class: HashMap<&str, &str> = f
        .computes
        .iter()
        .map(|d| (d.path.as_str(), "nic"))
        .chain(
            f.switches
                .iter()
                .map(|s| (s.path.as_str(), s.tier.as_str())),
        )
        .collect();
    let mut catalogs: BTreeMap<String, BTreeSet<Option<String>>> = BTreeMap::new();
    for t in &f.transceivers {
        let c = t
            .device_path
            .as_deref()
            .and_then(|d| class.get(d))
            .copied()
            .unwrap_or("?");
        catalogs
            .entry(c.to_owned())
            .or_default()
            .insert(t.catalog_ref.clone());
    }
    catalogs
}

/// Installed optics are uniform per device class (one catalog reference each). `catalogs` may be
/// the union over several models: uniformity is a property of the whole hall.
pub fn optics_violations(catalogs: &BTreeMap<String, BTreeSet<Option<String>>>) -> Vec<String> {
    if catalogs.values().any(|c| c.len() != 1) {
        return vec![format!(
            "optics are not uniform per device class: {catalogs:?}"
        )];
    }
    Vec::new()
}

/// Hierarchy: every device is a node of the right kind, each path once.
pub fn hierarchy_violations(f: &FabricDef) -> Vec<String> {
    use fabric_model::schema::NodeKind;
    let mut bad = Vec::new();
    let nodes: HashMap<&str, _> = f
        .graph_hierarchy
        .iter()
        .map(|n| (n.path.as_str(), n))
        .collect();
    if nodes.len() != f.graph_hierarchy.len() {
        bad.push("hierarchy path twice".into());
    }
    for d in &f.computes {
        if nodes.get(d.path.as_str()).map(|n| &n.kind) != Some(&NodeKind::Compute) {
            bad.push(format!("{} is not a Compute node", d.path));
            break;
        }
    }
    for s in &f.switches {
        let ok = nodes
            .get(s.path.as_str())
            .is_some_and(|n| matches!(n.kind, NodeKind::Switch | NodeKind::NvSwitch));
        if !ok {
            bad.push(format!("{} is not a switch node", s.path));
            break;
        }
    }
    bad
}

/// The intent's planes carry their ordinals, the structure leaves the plane identity unknown. The
/// plane scopes are the hall's, not a unit's.
pub fn plane_scope_violations(f: &FabricDef, h: &Hs) -> Vec<String> {
    use fabric_model::schema::NodeKind;
    let mut bad = Vec::new();
    let nodes: HashMap<&str, _> = f
        .graph_hierarchy
        .iter()
        .map(|n| (n.path.as_str(), n))
        .collect();
    for p in 0..h.nics {
        let plane = format!("DC/HALL/planes[{p}]/plane");
        let ok = nodes.get(plane.as_str()).is_some_and(|n| {
            n.kind == NodeKind::Plane
                && n.logical_plane_ordinal == h.plane_ordinals.then_some(p as u32)
        });
        if !ok {
            bad.push(format!("plane scope {plane}"));
        }
    }
    bad
}

pub fn hall_analyses(
    f: &FabricDef,
    view: &fabric_model::materialized::MaterializedView,
    h: &Hs,
    e: &Expected,
) -> Vec<String> {
    let mut bad = structure_violations(f, view, e);
    if h.panel_u.is_none() {
        // The structure originals leave the endpoint panel's rack unit unknown, checked in
        // `inventory_violations`; generic panel placement is not required of them.
        bad.retain(|b| !(b.starts_with("panel ") && b.ends_with("placement None")));
    }
    bad.extend(inventory_violations(f, h));
    bad.extend(nvlink_violations(f, h));
    bad.extend(graph_violations(f, e));
    bad
}

pub fn assert_model(h: &Hs, f: &FabricDef) {
    let started = Instant::now();
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    let violations = hall_analyses(f, &view, h, &h.expected());
    assert!(
        violations.is_empty(),
        "{}: {:#?}",
        h.project,
        &violations[..violations.len().min(8)]
    );
    assert!(
        view.constraint_results
            .iter()
            .all(|c| c.severity != "error"),
        "{:?}",
        view.constraint_results
            .iter()
            .filter(|c| c.severity == "error")
            .take(3)
            .collect::<Vec<_>>()
    );
    let failures = fabric_trust::validate_materialized(f, &view);
    assert!(
        failures.is_empty(),
        "{:?}",
        &failures[..failures.len().min(3)]
    );
    eprintln!(
        "analysis {} seconds={:.2}",
        h.project,
        started.elapsed().as_secs_f64()
    );
}

/// Copy a project with flattened libraries to a temporary directory, optionally overriding
/// parameters. The caller may edit the staged files before compiling.
pub fn stage(project: &str, parameters: Option<Value>) -> tempfile::TempDir {
    let original = root().join("examples/designs").join(project);
    assert!(
        original.join("design.v").is_file(),
        "the complete original needs a native project at {}",
        original.display()
    );
    let dir = tempfile::tempdir().unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), dir.path().join(file)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    fs::create_dir(dir.path().join("lib")).unwrap();
    let mut sources = vec![Value::from("design.v")];
    for source in manifest["sources"].as_array().unwrap().iter().skip(1) {
        let path = original.join(source.as_str().unwrap());
        let name = format!(
            "{}_{}",
            path.parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap(),
            path.file_name().unwrap().to_str().unwrap()
        );
        fs::copy(&path, dir.path().join("lib").join(&name)).unwrap();
        sources.push(format!("lib/{name}").into());
    }
    manifest["sources"] = sources.into();
    let mut specifications = Vec::new();
    for (index, specification) in manifest["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let name = format!("specifications{index}.json");
        fs::copy(
            original.join(specification.as_str().unwrap()),
            dir.path().join(&name),
        )
        .unwrap();
        specifications.push(Value::from(name));
    }
    manifest["specifications"] = specifications.into();
    if let Some(parameters) = parameters {
        manifest["parameters"] = parameters;
    }
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    dir
}
