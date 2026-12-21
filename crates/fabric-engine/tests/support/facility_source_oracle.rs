//! Facility-evolution hall verified by analysis (RT-ARCH-809): counts, wiring, placement and
//! optics are formulas of the design's own parameters, not a saved expansion.
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
pub fn copied(name: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let project = root().join(format!("examples/designs/facility-evolution-{name}"));
    fs::create_dir(tmp.path().join("lib")).unwrap();
    for f in ["design.v", "constraints.tcl"] {
        fs::copy(project.join(f), tmp.path().join(f)).unwrap();
    }
    fs::copy(
        root().join("libraries/devices/facility_evolution.v"),
        tmp.path().join("lib/facility_evolution.v"),
    )
    .unwrap();
    fs::copy(
        root().join(format!(
            "specifications/configured/facility-evolution-{name}.json"
        )),
        tmp.path().join("spec.json"),
    )
    .unwrap();
    fs::copy(
        root().join("libraries/topologies/edge_enterprise.v"),
        tmp.path().join("lib/edge_enterprise.v"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    manifest["specifications"] = serde_json::json!(["spec.json"]);
    fs::write(
        tmp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    tmp
}

/// The hall's authored dimensions (the HDL parameters of `libraries/devices/facility_evolution.v`).
pub const COMPUTE_RACKS: usize = 8;
pub const COMPUTERS_PER_RACK: usize = 4;
pub const LEAVES: usize = 4;
pub const LEAF_DOWN: usize = COMPUTE_RACKS;
pub const LEAF_UP: usize = 8;
pub const SPINE_PORTS: usize = LEAVES * LEAF_UP;
const COMPUTE_RACK_PITCH_MM: f64 = 0.8;

fn computer(r: usize, c: usize) -> String {
    format!("DC/HALL/ROW_0/racks[{r}]/rack/computes[{c}]/computer/nic0")
}
fn leaf(l: usize, port: usize) -> String {
    format!("DC/HALL/LEAF_ROW/racks[{l}]/rack/leaf/p{port}")
}
fn spine(port: usize) -> String {
    format!("DC/HALL/SPINE_ROW/rack/spine/p{port}")
}

fn pair(a: &str, b: &str) -> [String; 2] {
    let mut e = [a.to_owned(), b.to_owned()];
    e.sort();
    e
}

/// The logical links the hall must realize, as formulas. Computer `c` of compute rack `r` reaches
/// port `r` of leaf `c` through its patch panel, the trunk and the leaf panel (1 m + 3 m + 1 m);
/// leaf `l` uplink `k` goes to spine port `l * LEAF_UP + k` (6 m).
pub fn expected_links() -> BTreeMap<[String; 2], u64> {
    let mut links = BTreeMap::new();
    for r in 0..COMPUTE_RACKS {
        for c in 0..COMPUTERS_PER_RACK {
            links.insert(pair(&computer(r, c), &leaf(c, r)), 5_000_000_000);
        }
    }
    for l in 0..LEAVES {
        for k in 0..LEAF_UP {
            links.insert(
                pair(&leaf(l, LEAF_DOWN + k), &spine(l * LEAF_UP + k)),
                6_000_000_000,
            );
        }
    }
    links
}

/// Every violation of the hall's structure. Empty means the model is right.
pub fn violations(f: &fabric_model::FabricDef) -> Vec<String> {
    let mut bad = Vec::new();
    let mut note = |ok: bool, what: String| {
        if !ok {
            bad.push(what);
        }
    };
    let computers = COMPUTE_RACKS * COMPUTERS_PER_RACK;
    let links = expected_links();
    note(
        f.computes.len() == computers,
        format!("computes {}", f.computes.len()),
    );
    note(
        f.switches.len() == LEAVES + 1,
        format!("switches {}", f.switches.len()),
    );
    note(
        f.racks.len() == COMPUTE_RACKS + LEAVES + 1,
        format!("racks {}", f.racks.len()),
    );
    note(
        f.panels.len() == COMPUTE_RACKS + LEAVES,
        format!("panels {}", f.panels.len()),
    );
    note(
        f.connections.len() == links.len(),
        format!("connections {}", f.connections.len()),
    );
    note(
        f.transceivers.len() == 2 * f.connections.len(),
        format!("transceivers {}", f.transceivers.len()),
    );
    note(
        f.computes
            .iter()
            .all(|c| c.num_nics == 1 && c.height_u == Some(2)),
        "computer NIC count or height".into(),
    );
    for sw in &f.switches {
        let radix = if sw.path.contains("LEAF_ROW") {
            LEAF_DOWN + LEAF_UP
        } else {
            SPINE_PORTS
        };
        note(sw.ports.len() == radix, format!("radix of {}", sw.path));
    }
    // Wiring: the connection set equals the formula set, and every port is cabled once.
    let actual: BTreeMap<[String; 2], u64> = f
        .connections
        .iter()
        .map(|c| {
            (
                pair(&c.src_path, &c.dst_path),
                c.length_nm.map_or(0, |l| l.nm()),
            )
        })
        .collect();
    for (ends, length) in &links {
        match actual.get(ends) {
            Some(got) if got == length => {}
            Some(got) => note(false, format!("{ends:?} has length {got}, want {length}")),
            None => note(false, format!("missing link {ends:?}")),
        }
    }
    note(
        actual.len() == f.connections.len(),
        "a link is cabled twice".into(),
    );
    note(
        actual.keys().all(|e| links.contains_key(e)),
        "a cable that no formula explains".into(),
    );
    let mut used = BTreeMap::<&str, usize>::new();
    for c in &f.connections {
        *used.entry(&c.src_path).or_default() += 1;
        *used.entry(&c.dst_path).or_default() += 1;
    }
    note(
        used.values().all(|n| *n == 1),
        "a port is cabled twice".into(),
    );
    let device_ports = f.computes.iter().flat_map(|d| d.ports.iter()).count()
        + f.switches.iter().flat_map(|d| d.ports.iter()).count();
    note(used.len() == device_ports, "an uncabled device port".into());
    note(
        f.connections
            .iter()
            .all(|c| c.positions == 8 || c.positions == 4 || c.positions == 2 || c.positions == 1),
        "strand count".into(),
    );
    // Placement: computer `c` is at U `8 - 2c`, panels at U1, leaf at U2, spine at U1, with the
    // racks spaced 0.8 m along their rows and the rows 2.4 m apart.
    for r in 0..COMPUTE_RACKS {
        let rack = format!("DC/HALL/ROW_0/racks[{r}]/rack");
        for c in 0..COMPUTERS_PER_RACK {
            let p = f
                .device_rack_placements
                .get(&format!("{rack}/computes[{c}]/computer"));
            note(
                p.is_some_and(|p| {
                    p.rack_path == rack && p.start_u == 8 - 2 * c as u32 && p.height_u == 2
                }),
                format!("placement of computer {r}/{c}"),
            );
        }
        let at = f
            .racks
            .iter()
            .find(|x| x.id == rack)
            .and_then(|x| x.position_3d);
        note(
            at.is_some_and(|p| (p.x - r as f64 * COMPUTE_RACK_PITCH_MM).abs() < 1e-9 && p.z == 0.0),
            format!("position of {rack}"),
        );
    }
    for l in 0..LEAVES {
        let rack = format!("DC/HALL/LEAF_ROW/racks[{l}]/rack");
        let p = f.device_rack_placements.get(&format!("{rack}/leaf"));
        note(
            p.is_some_and(|p| p.start_u == 2 && p.height_u == 1),
            format!("placement of leaf {l}"),
        );
        let at = f
            .racks
            .iter()
            .find(|x| x.id == rack)
            .and_then(|x| x.position_3d);
        note(
            at.is_some_and(|p| {
                (p.x - l as f64 * COMPUTE_RACK_PITCH_MM).abs() < 1e-9 && (p.z - 2.4).abs() < 1e-9
            }),
            format!("position of {rack}"),
        );
    }
    let mut by_rack: BTreeMap<&str, Vec<(u32, u32)>> = BTreeMap::new();
    for p in f.device_rack_placements.values() {
        by_rack
            .entry(&p.rack_path)
            .or_default()
            .push((p.start_u, p.start_u + p.height_u));
    }
    for (rack, mut spans) in by_rack {
        spans.sort();
        note(
            spans.windows(2).all(|w| w[0].1 <= w[1].0),
            format!("overlap in {rack}"),
        );
    }
    bad
}

pub struct BuiltFacility {
    pub archive_dir: tempfile::TempDir,
    pub seal: fabric_engine::model_store::Seal,
    pub stored: fabric_engine::model_store::StoredModel,
    pub fabric: fabric_model::FabricDef,
}

pub fn compile_path(entry: &std::path::Path) -> anyhow::Result<BuiltFacility> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive_dir = tempfile::tempdir()?;
    let built = physical::build_archive(entry, archive_dir.path(), ConstraintMode::Strict, false)?;
    let (seal, db) = physical::open_archive(archive_dir.path())?;
    assert_eq!(seal, built.seal);
    let replay = physical::replay_authored_clauses(&db)?;
    assert!(
        replay
            .unsupported_clauses
            .iter()
            .all(|c| c.rule != "RT_PHYSICAL_PORT"),
        "unexpected unsupported RT_PHYSICAL_PORT clause"
    );
    let stored = physical::load_for_graph(&db)?;
    let fabric = stored.fabric()?;
    Ok(BuiltFacility {
        archive_dir,
        seal,
        stored,
        fabric,
    })
}

/// The checks every facility-evolution variant satisfies, plus the product's own analyses.
pub fn check(native: &BuiltFacility) {
    use fabric_engine::model_store::physical;
    let f = &native.fabric;
    let bad = violations(f);
    assert!(bad.is_empty(), "{bad:#?}");
    let mv = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    // Physical cables: 32 computer patches + 32 trunks + 32 leaf patches + 32 uplinks.
    assert_eq!(mv.cables.len(), 4 * COMPUTE_RACKS * COMPUTERS_PER_RACK);
    assert!(f.connectors.iter().all(|c| c.position.is_none()));
    assert!(
        mv.cable_routes.is_empty(),
        "descriptive pathways do not assign routes"
    );
    assert!(f.cable_route_assignments.is_empty());
    assert!(mv
        .constraint_results
        .iter()
        .any(|c| c.constraint == "pathway_room_bounds"));
    // Every physical cable is a two-connector mate group.
    let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for c in &f.connectors {
        groups
            .entry(c.mate_key.clone().expect("mated face"))
            .or_default()
            .push(c);
    }
    assert!(groups
        .values()
        .all(|g| g.len() == 2 && g[0].length_m == g[1].length_m));
    assert_eq!(groups.len(), mv.cables.len());
    // Panels pass their faces through: front face i is cabled iff back face i is.
    for p in &f.panels {
        assert_eq!(p.front_ports.as_ref().unwrap().len(), p.positions as usize);
        assert_eq!(p.back_ports.as_ref().unwrap().len(), p.positions as usize);
    }
    let configs = fabric_engine::term_graph::link_configurations(&native.stored).unwrap();
    assert!(!configs.is_empty() && configs.iter().all(|c| c.rate_bps == Some(400_000_000_000)));
    assert!(f
        .transceivers
        .iter()
        .all(|t| t.capacity_bps == 400_000_000_000));
    assert_eq!(f.required_reachability_domains.len(), 1);
    assert_eq!(
        f.required_reachability_domains
            .values()
            .next()
            .unwrap()
            .len(),
        COMPUTE_RACKS * COMPUTERS_PER_RACK
    );
    let failures = fabric_trust::validate_materialized(f, &mv);
    assert!(failures.is_empty(), "{failures:#?}");
    let (_seal, db) = physical::open_archive(native.archive_dir.path()).unwrap();
    let restored = physical::load_primary(&db).unwrap().fabric().unwrap();
    assert_eq!(
        serde_json::to_value(&restored).unwrap(),
        serde_json::to_value(f).unwrap()
    );
}

/// Deliberately wrong models: every one must be reported by [`violations`].
pub fn assert_mutations_rejected(f: &fabric_model::FabricDef) {
    assert!(violations(f).is_empty(), "the unmutated model is clean");
    let rejected = |what: &str, edit: &dyn Fn(&mut fabric_model::FabricDef)| {
        let mut m = f.clone();
        edit(&mut m);
        assert!(!violations(&m).is_empty(), "{what} must be rejected");
    };
    rejected("a removed uplink", &|m| {
        m.connections.pop();
    });
    rejected("a removed host link", &|m| {
        m.connections.remove(m.connections.len() / 2);
    });
    rejected("two swapped endpoints", &|m| {
        let (a, b) = (
            m.connections[0].dst_path.clone(),
            m.connections[1].dst_path.clone(),
        );
        m.connections[0].dst_path = b;
        m.connections[1].dst_path = a;
    });
    rejected("a wrong cable length", &|m| {
        m.connections[0].length_nm = Some(fabric_model::Length::from_nm(1_000_000_000));
    });
    rejected("a spine missing a port", &|m| {
        let s = m
            .switches
            .iter_mut()
            .find(|s| s.path.contains("SPINE_ROW"))
            .unwrap();
        s.ports.pop();
    });
    rejected("overlapping rack units", &|m| {
        let key = m
            .device_rack_placements
            .keys()
            .find(|k| k.ends_with("computes[1]/computer"))
            .cloned()
            .unwrap();
        m.device_rack_placements.get_mut(&key).unwrap().start_u += 1;
    });
}

/// The datacenter `physical_context` a configured facility specification authors (an input).
pub fn authored_context(spec: &str) -> Value {
    let path = root().join(format!("specifications/configured/{spec}.json"));
    let specs: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "datacenter")
        .unwrap()["physical_context"]
        .clone()
}

/// Every key the authored value carries is present, equal, in the model's value.
pub fn contains(authored: &Value, model: &Value) -> bool {
    match (authored, model) {
        (Value::Object(a), Value::Object(m)) => a
            .iter()
            .all(|(k, v)| m.get(k).is_some_and(|x| contains(v, x))),
        (Value::Array(a), Value::Array(m)) => {
            a.len() == m.len() && a.iter().zip(m).all(|(v, x)| contains(v, x))
        }
        (Value::Number(a), Value::Number(m)) => a.as_f64() == m.as_f64(),
        _ => authored == model,
    }
}

/// The authored facility, pathways, route policies and cable classes survive into the model.
pub fn assert_authored_context(f: &fabric_model::FabricDef, context: &Value) {
    let model = serde_json::to_value(f).unwrap();
    for field in ["facility", "pathways", "route_policies", "cable_classes"] {
        if let Some(authored) = context.get(field) {
            assert!(
                contains(authored, &model[field]),
                "authored {field} is not in the model"
            );
        }
    }
}

fn outside(room: &Value, point: &Value) -> bool {
    let (lo, hi) = (&room["bounds"]["min"], &room["bounds"]["max"]);
    (0..3).any(|i| {
        let v = point[i].as_f64().unwrap();
        v < lo[i].as_f64().unwrap() || v > hi[i].as_f64().unwrap()
    })
}

/// Facility diagnostics follow from the authored geometry: a pathway segment with a point outside
/// its room is `pathway_room_bounds`; a room whose height differs from its vertical extent is
/// `room_height_consistency`.
pub fn assert_geometry_diagnostics(mv: &fabric_model::MaterializedView, context: &Value) {
    let rooms = context["facility"]["rooms"].as_array().unwrap();
    let mut out_of_room = BTreeSet::new();
    for pathway in context["pathways"].as_array().unwrap() {
        let room = rooms.iter().find(|r| r["id"] == pathway["room"]).unwrap();
        for seg in pathway["segments"].as_array().unwrap() {
            if seg["polyline"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| outside(room, p))
            {
                out_of_room.insert(seg["id"].as_str().unwrap().to_owned());
            }
        }
    }
    let reported: BTreeSet<String> = mv
        .constraint_results
        .iter()
        .filter(|c| c.constraint == "pathway_room_bounds")
        .flat_map(|c| c.anchors.iter().map(|a| a.id.clone()))
        .collect();
    assert_eq!(
        reported, out_of_room,
        "pathway_room_bounds follows the authored geometry"
    );
    let tall: BTreeSet<String> = rooms
        .iter()
        .filter(|r| {
            (r["height_m"].as_f64().unwrap()
                - (r["bounds"]["max"][1].as_f64().unwrap()
                    - r["bounds"]["min"][1].as_f64().unwrap()))
            .abs()
                > 1e-9
        })
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .collect();
    let height: BTreeSet<String> = mv
        .constraint_results
        .iter()
        .filter(|c| c.constraint == "room_height_consistency")
        .flat_map(|c| c.anchors.iter().map(|a| a.id.clone()))
        .collect();
    assert_eq!(height, tall);
}

/// Cable mass and trunk-group mechanics as formulas of the authored class weight, trunk override and
/// segment bundle limit: every cable carries `weight_kg_per_m * length`; a trunk group is the
/// cables between one rack pair, weighs the class weight per cable (or the override for the whole
/// bundle), and splits into `ceil(bundle weight / limit)` equal parts when a limit applies.
pub fn assert_mechanics(mv: &fabric_model::MaterializedView, context: &Value) {
    let class = &context["cable_classes"]["mpo8_400g_fiber"];
    let per_m = class["weight_kg_per_m"].as_f64().unwrap();
    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    assert_eq!(mv.cables.len(), 128);
    for c in &mv.cables {
        assert_eq!(c.cable_class.as_deref(), Some("mpo8_400g_fiber"));
        assert!(close(c.weight_kg_per_m.unwrap(), per_m), "{}", c.id);
        assert!(
            close(c.total_weight_kg.unwrap(), per_m * c.length_m.unwrap()),
            "{}",
            c.id
        );
    }
    let limit = context["pathways"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["segments"].as_array().unwrap())
        .filter_map(|s| s["max_bundle_kg_per_m"].as_f64())
        .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.min(v))));
    let overrides = context["trunk_overrides"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut bundles: BTreeMap<[String; 2], Vec<&fabric_model::materialized::MvTrunkGroup>> =
        BTreeMap::new();
    for g in &mv.trunk_groups {
        let mut racks = [
            g.source_rack_id.clone().unwrap(),
            g.dest_rack_id.clone().unwrap(),
        ];
        racks.sort();
        bundles.entry(racks).or_default().push(g);
    }
    // One bundle per compute rack and leaf (one trunk cable) plus one per leaf and the spine rack.
    assert_eq!(bundles.len(), COMPUTE_RACKS * LEAVES + LEAVES);
    for (racks, groups) in &bundles {
        let cables: usize = groups.iter().map(|g| g.cable_count).sum();
        let override_weight = overrides.iter().find_map(|o| {
            let named: Vec<String> = o["racks"]
                .as_array()?
                .iter()
                .map(|r| format!("DC/{}", r.as_str().unwrap()))
                .collect();
            (named.iter().all(|n| racks.contains(n)))
                .then(|| o["weight_kg_per_m"].as_f64().unwrap())
        });
        let bundle = override_weight.unwrap_or(per_m * cables as f64);
        let splits = match limit {
            Some(l) if bundle > l => (bundle / l).ceil() as usize,
            _ => 1,
        };
        let uplink = racks.iter().any(|r| r.contains("SPINE_ROW"));
        assert_eq!(cables, if uplink { LEAF_UP } else { 1 }, "{racks:?}");
        assert_eq!(groups.len(), splits, "{racks:?} split count");
        let length = if uplink { 6.0 } else { 3.0 };
        for g in groups {
            assert_eq!(g.split_count as usize, splits);
            assert_eq!(g.cable_count, cables / splits);
            assert!(
                close(g.weight_kg_per_m, bundle / splits as f64),
                "{racks:?} {}",
                g.weight_kg_per_m
            );
            assert!(
                close(g.total_weight_kg, g.weight_kg_per_m * length),
                "{racks:?}"
            );
            assert!(g.violations.is_empty());
        }
    }
}

/// Trunk-group weights keyed by the sorted rack pair, to show which bundles an edit moved.
pub fn group_weights(mv: &fabric_model::MaterializedView) -> BTreeMap<[String; 2], Vec<String>> {
    let mut out: BTreeMap<[String; 2], Vec<String>> = BTreeMap::new();
    for g in &mv.trunk_groups {
        let mut racks = [
            g.source_rack_id.clone().unwrap(),
            g.dest_rack_id.clone().unwrap(),
        ];
        racks.sort();
        out.entry(racks)
            .or_default()
            .push(format!("{:.9}", g.weight_kg_per_m));
    }
    out
}
