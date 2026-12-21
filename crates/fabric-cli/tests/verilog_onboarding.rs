//! Real authoring and source-free admission for both independently qualified onboarding models.
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
#[path = "support/fresh_model.rs"]
mod fresh_model;

fn term_doc(dir: &std::path::Path) -> Value {
    let (_, stored) = fresh_model::load(dir);
    let view = stored.flat_view().unwrap();
    serde_json::json!({
        "fabric": view.fabric,
        "components": view.components,
        "component_bindings": view.component_bindings,
        "power_budgets": {"assessments": stored.disclosures().unwrap().power_budgets},
    })
}

/// The exact database bytes published by the build.
fn model_bytes_of(dir: &std::path::Path) -> Vec<u8> {
    fs::read(dir.join("model.sqlite")).unwrap()
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn ok(o: Output) -> Vec<u8> {
    assert!(
        o.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    o.stdout
}
#[test]
fn onboarding_cli_preserves_installed_optics_and_exact_saved_model_without_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, counts) in [
        ("onboarding-leaf-spine", (8, 3, 5, 16, 56)),
        ("onboarding-four-planes", (16, 12, 16, 128, 448)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::create_dir(source.join("lib")).unwrap();
        let original = root.join(format!("examples/designs/{name}"));
        for file in ["design.v", "constraints.tcl"] {
            fs::copy(original.join(file), source.join(file)).unwrap();
        }
        fs::copy(
            root.join("libraries/devices/onboarding.v"),
            source.join("lib/onboarding.v"),
        )
        .unwrap();
        fs::copy(
            root.join("specifications/configured/onboarding.json"),
            source.join("specs.json"),
        )
        .unwrap();
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
        manifest["library_dirs"] = json!(["lib"]);
        manifest["specifications"] = json!(["specs.json"]);
        fs::write(
            source.join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let validated: Value = serde_json::from_slice(&ok(cli()
            .arg("validate")
            .arg(source.join("design.v"))
            .args(["--format", "json"])
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(validated["passed"], true);
        assert_eq!(validated["authority"]["evidence_level"], "diagnostic_only");
        let graph = dir.path().join("onboarding.graph");
        ok(cli()
            .arg("build")
            .arg(source.join("design.v"))
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap());
        let expected = term_doc(&graph);
        let model_bytes = model_bytes_of(&graph);
        let before: Value =
            serde_json::from_slice(&ok(cli().arg("inspect").arg(&graph).output().unwrap()))
                .unwrap();
        let f = &expected["fabric"];
        assert_eq!(
            (
                f["computes"].as_array().unwrap().len(),
                f["switches"].as_array().unwrap().len(),
                f["racks"].as_array().unwrap().len(),
                f["connections"].as_array().unwrap().len(),
                f["transceivers"].as_array().unwrap().len()
            ),
            counts
        );
        assert!(f["transceivers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["part"].is_null() && t["catalog_ref"].is_string()));
        assert!(!f["source_origins"].is_null());
        fs::remove_dir_all(source).unwrap();
        let inspected: Value = serde_json::from_slice(&ok(cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("inspect")
            .arg(&graph)
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(inspected, before);
        assert_eq!(term_doc(&graph), expected);
        assert_eq!(model_bytes_of(&graph), model_bytes);
        let validated: Value = serde_json::from_slice(&ok(cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("validate")
            .arg(&graph)
            .args(["--format", "json"])
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(validated["passed"], true);
        assert_eq!(validated["authority"]["evidence_level"], "diagnostic_only");
    }
}

// ---------------------------------------------------------------------------------------------
// The corpus analysis of `onboarding-leaf-spine` (RT-ARCH-809, formerly `examples/verilog/corpus.py`
// and `tests/verilog/test_corpus.py`): formulas of the design's own parameters and invariants read
// from the model, on the flat view of the term model the CLI sealed (`term_doc`). The product has
// no flat export; this is a test oracle on a small design. Every check of the Python analysis and
// every mutation its tests applied is here: a swapped cable, a longer cable, a removed cable, lost
// or wrong optics, wrong device heights, an overlapping and an overflowing rack placement.
// ---------------------------------------------------------------------------------------------

type Check = Result<(), String>;

fn require(condition: bool, message: impl Into<String>) -> Check {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

fn arr<'a>(value: &'a Value, key: &str) -> &'a Vec<Value> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is not a list"))
}

fn s<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} is not a string in {value}"))
}

fn pair(a: &str, b: &str) -> (String, String) {
    let mut ends = [a.to_owned(), b.to_owned()];
    ends.sort();
    let [first, second] = ends;
    (first, second)
}

fn device_ports(fabric: &Value) -> std::collections::BTreeSet<String> {
    arr(fabric, "computes")
        .iter()
        .chain(arr(fabric, "switches"))
        .flat_map(|device| arr(device, "ports").iter().map(|p| s(p, "path").to_owned()))
        .collect()
}

/// Invariants every built example satisfies, read from the model alone.
fn common_analysis(name: &str, fabric: &Value) -> Check {
    let ports = device_ports(fabric);
    let mut used = std::collections::BTreeSet::new();
    for connection in arr(fabric, "connections") {
        for end in [s(connection, "src_path"), s(connection, "dst_path")] {
            require(
                ports.contains(end),
                format!("{name}: connections parity: {end} is not a device port"),
            )?;
            require(
                used.insert(end.to_owned()),
                format!("{name}: connections parity: port {end} is cabled twice"),
            )?;
        }
    }
    let mut mates = std::collections::BTreeMap::<String, Vec<&Value>>::new();
    for connector in arr(fabric, "connectors") {
        mates
            .entry(s(connector, "mate_key").to_owned())
            .or_default()
            .push(connector);
    }
    for (key, group) in &mates {
        require(
            group.len() == 2
                && group[0]["length_m"] == group[1]["length_m"]
                && group[0]["connector_type"] == group[1]["connector_type"],
            format!("{name}: connectors parity: {key} is not a mated pair"),
        )?;
    }
    Ok(())
}

/// Optics: every device port is covered by exactly one optic (a breakout optic covers all the
/// lane ports of its face), both ends of a cable carry the same lane rate, and an optic names a
/// connector type and a form factor.
fn check_optics(name: &str, fabric: &Value) -> Check {
    check_optics_expecting(name, fabric, false)
}

/// `expect_none`: the design authors no optics at all.
fn check_optics_expecting(name: &str, fabric: &Value, expect_none: bool) -> Check {
    if expect_none {
        return require(
            arr(fabric, "transceivers").is_empty(),
            format!("{name}: optics parity: unauthored optics"),
        );
    }
    let ports = device_ports(fabric);
    let mut covered = Vec::<String>::new();
    let mut rate = std::collections::BTreeMap::<String, u64>::new();
    for optic in arr(fabric, "transceivers") {
        let faces: Vec<String> = optic["connector_lane_ports"]
            .as_array()
            .map(|faces| {
                faces
                    .iter()
                    .flat_map(|face| face.as_array().unwrap().iter())
                    .map(|p| p.as_str().unwrap().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        let lanes = if faces.is_empty() {
            vec![s(optic, "bind_port").to_owned()]
        } else {
            faces
        };
        let capacity = optic["capacity_bps"].as_u64().unwrap();
        for lane in &lanes {
            rate.insert(lane.clone(), capacity / lanes.len() as u64);
            require(
                optic["connector_types"]
                    .as_array()
                    .is_some_and(|types| !types.is_empty())
                    && !optic["form_factor"].is_null(),
                format!("{name}: optics parity: incomplete optic"),
            )?;
        }
        covered.extend(lanes);
    }
    covered.sort();
    require(
        covered == ports.iter().cloned().collect::<Vec<_>>(),
        format!("{name}: optics parity: ports not covered exactly once"),
    )?;
    let mut ends = std::collections::BTreeSet::new();
    for connection in arr(fabric, "connections") {
        let (src, dst) = (s(connection, "src_path"), s(connection, "dst_path"));
        require(
            rate.get(src) == rate.get(dst),
            format!("{name}: optics parity: cable ends differ in rate"),
        )?;
        ends.insert(src.to_owned());
        ends.insert(dst.to_owned());
    }
    require(
        ends.len() == 2 * arr(fabric, "connections").len(),
        format!("{name}: optics parity: cable endpoints"),
    )
}

/// Per-device rack units authored in the HDL (`HEIGHT_U`).
fn check_heights(name: &str, fabric: &Value, compute_u: u64, switch_u: u64) -> Check {
    require(
        arr(fabric, "computes")
            .iter()
            .all(|d| d["height_u"] == compute_u)
            && arr(fabric, "switches")
                .iter()
                .all(|d| d["height_u"] == switch_u),
        format!("{name}: device height parity mismatch"),
    )
}

/// `expected` maps a sorted endpoint pair to (strands, length in nm).
fn expect_connections(
    name: &str,
    fabric: &Value,
    expected: &std::collections::BTreeMap<(String, String), (u64, u64)>,
) -> Check {
    let mut actual = std::collections::BTreeMap::new();
    for connection in arr(fabric, "connections") {
        let key = pair(s(connection, "src_path"), s(connection, "dst_path"));
        let value = (
            connection["positions"].as_u64().unwrap(),
            connection["length_nm"].as_u64().unwrap(),
        );
        require(
            actual.insert(key, value).is_none(),
            format!("{name}: connections parity: duplicate cable"),
        )?;
    }
    require(
        &actual == expected,
        format!("{name}: connections parity mismatch"),
    )
}

/// Two rows of one four-computer rack and one leaf each, one spine (`ROWS=2`): computer `i` of
/// row `r` is on leaf `r` port `i` (2 m); leaf uplink `k` (port 8 + k) goes to spine port
/// `r * 4 + k` (8 m), duplex fiber (2 strands).
fn check_onboarding_leaf_spine(fabric: &Value) -> Check {
    let name = "onboarding-leaf-spine";
    let (rows, nodes, uplinks) = (2u64, 4u64, 4u64);
    let (down_nm, up_nm) = (2_000_000_000u64, 8_000_000_000u64);
    let leaf = |r: u64| format!("DC/HALL/rows[{r}]/row/planes[0]/rack/leaf");
    let spine = "DC/HALL/planes[0]/row/rack/spine";
    let mut expected = std::collections::BTreeMap::new();
    for r in 0..rows {
        for i in 0..nodes {
            let node = format!("DC/HALL/rows[{r}]/row/racks[0]/rack/nodes[{i}]/node/nic0");
            expected.insert(pair(&node, &format!("{}/p{i}", leaf(r))), (2, down_nm));
        }
        for k in 0..uplinks {
            expected.insert(
                pair(
                    &format!("{}/p{}", leaf(r), 2 * nodes + k),
                    &format!("{spine}/p{}", r * uplinks + k),
                ),
                (2, up_nm),
            );
        }
    }
    expect_connections(name, fabric, &expected)?;
    require(
        arr(fabric, "computes").len() as u64 == rows * nodes
            && arr(fabric, "switches").len() as u64 == rows + 1,
        format!("{name}: devices parity mismatch"),
    )?;
    require(
        arr(fabric, "computes")
            .iter()
            .all(|d| d["num_nics"] == 1 && d["height_u"] == 2)
            && arr(fabric, "switches")
                .iter()
                .all(|sw| arr(sw, "ports").len() == 16),
        format!("{name}: devices parity mismatch"),
    )?;
    check_heights(name, fabric, 2, 1)?;
    check_optics(name, fabric)?;
    let racks: std::collections::BTreeMap<String, (f64, f64)> = arr(fabric, "racks")
        .iter()
        .map(|r| {
            (
                s(r, "id").to_owned(),
                (
                    r["position_3d"]["x"].as_f64().unwrap(),
                    r["position_3d"]["z"].as_f64().unwrap(),
                ),
            )
        })
        .collect();
    let mut want = std::collections::BTreeMap::new();
    want.insert(
        "DC/HALL/planes[0]/row/rack".to_owned(),
        (0.0, 2.4 * rows as f64),
    );
    for r in 0..rows {
        want.insert(
            format!("DC/HALL/rows[{r}]/row/racks[0]/rack"),
            (0.0, 2.4 * r as f64),
        );
        want.insert(
            format!("DC/HALL/rows[{r}]/row/planes[0]/rack"),
            (0.6, 2.4 * r as f64),
        );
    }
    require(
        racks.keys().eq(want.keys())
            && want.iter().all(|(key, (x, z))| {
                let (a, b) = racks[key];
                (a - x).abs() < 1e-9 && (b - z).abs() < 1e-9
            }),
        format!("{name}: racks parity mismatch"),
    )
}

/// Rack placement from the model: coverage, ownership, bounds and no U overlap.
fn compare_placement(model: &Value) -> Check {
    let fabric = &model["fabric"];
    let mut capacity = std::collections::BTreeMap::new();
    for rack in arr(fabric, "racks") {
        let id = s(rack, "id");
        let binding_id = model["components"][id]
            .as_str()
            .unwrap_or_else(|| panic!("rack {id} has no component binding"));
        capacity.insert(
            id.to_owned(),
            model["component_bindings"][binding_id]["facts"]["rack_units"]["value"]
                .as_u64()
                .unwrap_or_else(|| panic!("rack {id} states no rack_units")),
        );
    }
    let placements = fabric["device_rack_placements"].as_object().unwrap();
    let devices: Vec<&Value> = ["computes", "switches", "panels"]
        .iter()
        .flat_map(|key| arr(fabric, key).iter())
        .collect();
    let path_of = |device: &Value| {
        device["path"]
            .as_str()
            .or_else(|| device["id"].as_str())
            .unwrap()
            .to_owned()
    };
    require(
        placements
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            == devices
                .iter()
                .map(|d| path_of(d))
                .collect::<std::collections::BTreeSet<String>>(),
        "rack placement coverage parity",
    )?;
    let mut occupied = std::collections::BTreeMap::<String, std::collections::BTreeSet<u64>>::new();
    for device in devices {
        let path = path_of(device);
        let placement = &placements[&path];
        let rack = s(placement, "rack_path");
        require(
            placement["height_u"] == device["height_u"],
            format!("rack elevation parity: {path}: height"),
        )?;
        require(
            path.starts_with(&format!("{rack}/")),
            "rack ownership parity",
        )?;
        require(
            capacity.contains_key(rack),
            format!("rack elevation parity: {path}: unknown rack {rack}"),
        )?;
        let first = placement["start_u"].as_u64().unwrap();
        let last = first + placement["height_u"].as_u64().unwrap() - 1;
        require(
            first >= 1 && last <= capacity[rack],
            format!("rack elevation parity: {path}: outside rack capacity"),
        )?;
        let used = occupied.entry(rack.to_owned()).or_default();
        let units: std::collections::BTreeSet<u64> = (first..=last).collect();
        require(
            used.is_disjoint(&units),
            format!("rack elevation parity: {path}: overlaps another device"),
        )?;
        used.extend(units);
    }
    Ok(())
}

fn compare(name: &str, model: &Value) -> Check {
    let fabric = &model["fabric"];
    common_analysis(name, fabric)?;
    match name {
        "onboarding-leaf-spine" => check_onboarding_leaf_spine(fabric)?,
        "hdd-stream" => check_hdd_stream(fabric)?,
        "lane-diversity-800g-1xmpo16" => check_lane_diversity(fabric)?,
        other => panic!("no analysis of {other}"),
    }
    compare_placement(model)
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// One computer with 8 lanes (NICs); lane `p` is on plane `p`'s leaf port 0 (3 m trunk plus two
/// 1 m patches), and each leaf uplinks on port 1 to its plane's spine port 0 (6 m). The
/// computer's single optic is one `Mpo16` face carrying all 8 lanes at the far end's lane rate;
/// its panel breaks the face out 1:8 onto duplex LC.
fn check_lane_diversity(fabric: &Value) -> Check {
    let name = "lane-diversity-800g-1xmpo16";
    let planes = 8u64;
    let leaf = |p: u64| format!("DC/HALL/LEAF_ROW/planes[{p}]/plane/leaves[0]/rack/leaf");
    let spine = |p: u64| format!("DC/HALL/planes[{p}]/plane/spine_row/racks[0]/rack/spine");
    let node = "DC/HALL/rows[0]/row/racks[0]/rack/node0";
    let mut expected = std::collections::BTreeMap::new();
    for p in 0..planes {
        expected.insert(
            pair(&format!("{node}/nic{p}"), &format!("{}/p0", leaf(p))),
            (2, 5_000_000_000),
        );
        expected.insert(
            pair(&format!("{}/p1", leaf(p)), &format!("{}/p0", spine(p))),
            (2, 6_000_000_000),
        );
    }
    expect_connections(name, fabric, &expected)?;
    require(
        arr(fabric, "computes").len() == 1
            && arr(fabric, "computes")[0]["num_nics"] == planes
            && arr(fabric, "switches").len() as u64 == 2 * planes,
        format!("{name}: devices parity mismatch"),
    )?;
    let computer = &arr(fabric, "computes")[0];
    check_heights(name, fabric, 1, 1)?;
    check_optics(name, fabric)?;
    let own: Vec<&Value> = arr(fabric, "transceivers")
        .iter()
        .filter(|t| t["device_path"] == computer["path"])
        .collect();
    require(own.len() == 1, "breakout face parity")?;
    let optic = own[0];
    let faces = optic["connector_lane_ports"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    require(
        optic["connector_types"] == json!(["Mpo16"]) && faces.len() == 1,
        "breakout face parity",
    )?;
    let lanes: Vec<&str> = faces
        .iter()
        .flat_map(|f| f.as_array().unwrap().iter().map(|p| p.as_str().unwrap()))
        .collect();
    let distinct: std::collections::BTreeSet<&str> = lanes.iter().copied().collect();
    require(
        lanes.len() == distinct.len()
            && lanes.len() as u64 == computer["num_nics"].as_u64().unwrap(),
        "breakout ratio/lane coverage parity",
    )?;
    let ports: std::collections::BTreeSet<&str> = arr(computer, "ports")
        .iter()
        .map(|p| s(p, "path"))
        .collect();
    require(distinct == ports, "breakout lane endpoint parity")?;
    let far: std::collections::BTreeMap<&str, &Value> = arr(fabric, "transceivers")
        .iter()
        .filter(|t| t["device_path"] != computer["path"])
        .map(|t| (s(t, "bind_port"), t))
        .collect();
    let lane_rates: std::collections::BTreeSet<u64> = (0..planes)
        .map(|p| {
            far.get(format!("{}/p0", leaf(p)).as_str())
                .map(|t| t["capacity_bps"].as_u64().unwrap())
                .unwrap_or(0)
        })
        .collect();
    require(
        lane_rates.len() == 1
            && optic["capacity_bps"].as_u64().unwrap()
                == planes * lane_rates.iter().next().unwrap(),
        "breakout capacity parity",
    )?;
    let breakouts: Vec<&Value> = arr(fabric, "panels")
        .iter()
        .filter(|p| p["wiring"].is_object())
        .collect();
    require(
        breakouts.len() == 1,
        format!("{name}: panels parity mismatch"),
    )?;
    let panel = breakouts[0];
    let face_count = faces.len() as u64;
    let rack = node.rsplit_once('/').unwrap().0;
    require(
        panel["wiring"]
            == json!({"type": "breakout", "ratio": format!("{face_count}:{}", planes / face_count)})
            && panel["connector_type"] == optic["connector_types"][0]
            && panel["rack_id"] == rack,
        format!("{name}: panels parity mismatch"),
    )?;
    require(
        arr(fabric, "panels")
            .iter()
            .filter(|p| p["wiring"] == "straight_through")
            .count() as u64
            == planes,
        format!("{name}: panels parity mismatch"),
    )
}

/// Two hosts `A`, `B` on one leaf `N`: host nic0 to leaf port `i` over the cable the
/// specification declares (its length fact), each host's internal service topology and the
/// fabric resources agree with the specification that authors them.
fn check_hdd_stream(fabric: &Value) -> Check {
    let name = "hdd-stream";
    let spec: Value = serde_json::from_slice(
        &fs::read(repo_root().join("examples/designs/hdd-stream/specifications.json")).unwrap(),
    )
    .unwrap();
    let by_id: std::collections::BTreeMap<&str, &Value> = arr(&spec, "components")
        .iter()
        .map(|c| (s(c, "id"), c))
        .collect();
    let length_mm = by_id["configured.hdd-stream.fiber.v1"]["facts"]["length"]["value"]["literal"]
        .as_u64()
        .unwrap();
    let hosts = ["DC/A/machine/host", "DC/B/machine/host"];
    let mut expected = std::collections::BTreeMap::new();
    for (i, host) in hosts.iter().enumerate() {
        expected.insert(
            pair(&format!("{host}/nic0"), &format!("DC/N/leaf/p{i}")),
            (2, length_mm * 1_000_000),
        );
    }
    expect_connections(name, fabric, &expected)?;
    require(
        arr(fabric, "computes")
            .iter()
            .map(|c| s(c, "path"))
            .eq(hosts.iter().copied())
            && arr(fabric, "switches").len() == 1,
        format!("{name}: devices parity mismatch"),
    )?;
    check_heights(name, fabric, 1, 1)?;
    check_optics_expecting(name, fabric, true)?;
    type Capacities = std::collections::BTreeMap<String, Value>;
    let engine = |rows: &Vec<Value>| -> Capacities {
        rows.iter()
            .map(|r| {
                (
                    s(r, "id").to_owned(),
                    r["capacity_bytes_per_second"].clone(),
                )
            })
            .collect()
    };
    let literal = |rows: &Vec<Value>| -> Capacities {
        rows.iter()
            .map(|r| {
                (
                    s(r, "id").to_owned(),
                    r["capacity"]["value"]["literal"].clone(),
                )
            })
            .collect()
    };
    let resources = literal(arr(
        by_id["configured.hdd-stream.host.v1"],
        "service_resources",
    ));
    let topology = &fabric["internal_topology"];
    let mut owners: Vec<&str> = arr(topology, "instances")
        .iter()
        .map(|i| s(i, "owner_path"))
        .collect();
    owners.sort();
    require(owners == hosts, format!("{name}: owners parity mismatch"))?;
    let mut shapes = Vec::new();
    for instance in arr(topology, "instances") {
        let t = &instance["topology"];
        require(
            engine(arr(t, "resources")) == resources,
            format!("{name}: resources parity mismatch"),
        )?;
        let names: std::collections::BTreeMap<&str, &Value> = arr(t, "components")
            .iter()
            .map(|c| (s(c, "id"), c))
            .collect();
        for component in arr(t, "components") {
            let component_spec = by_id[s(component, "specification_id")];
            require(
                component["kind"] == component_spec["kind"],
                format!("{name}: components parity mismatch"),
            )?;
            let mut have: Vec<&str> = component["ports"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p.as_str().unwrap())
                .collect();
            let mut want: Vec<&str> = component_spec["interfaces"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            have.sort();
            want.sort();
            require(
                have == want,
                format!("{name}: components parity: ports of {}", s(component, "id")),
            )?;
        }
        for link in arr(t, "links") {
            for end in [&link["from"], &link["to"]] {
                let known = names.get(s(end, "component")).is_some_and(|c| {
                    by_id[s(c, "specification_id")]["interfaces"]
                        .get(s(end, "port"))
                        .is_some()
                });
                require(
                    known,
                    format!("{name}: links parity: {} endpoint {end}", s(link, "id")),
                )?;
            }
            let link_resources = arr(link, "resources");
            require(
                !link_resources.is_empty()
                    && link_resources
                        .iter()
                        .all(|r| resources.contains_key(r.as_str().unwrap())),
                format!("{name}: links parity mismatch"),
            )?;
        }
        let bound: Vec<&str> = arr(instance, "bindings")
            .iter()
            .map(|b| s(b, "fabric_port_path"))
            .collect();
        require(
            bound == [format!("{}/nic0", s(instance, "owner_path")).as_str()],
            format!("{name}: bindings parity mismatch"),
        )?;
        shapes.push(
            json!({"components": t["components"], "links": t["links"], "resources": t["resources"]})
                .to_string(),
        );
    }
    shapes.dedup();
    require(
        shapes.len() == 1,
        format!("{name}: the two hosts must share one internal topology"),
    )?;
    require(
        engine(arr(&topology["fabric"], "resources"))
            == literal(arr(
                by_id["configured.hdd-stream.datacenter.v1"],
                "service_resources",
            )),
        format!("{name}: fabric resources parity mismatch"),
    )?;
    let shared = by_id["configured.hdd-stream.fiber.v1"]["fabric_service_resources"].clone();
    let mut links: Vec<(String, String, String)> = arr(&topology["fabric"], "links")
        .iter()
        .map(|l| {
            (
                s(l, "from_port").to_owned(),
                s(l, "to_port").to_owned(),
                l["resources"].to_string(),
            )
        })
        .collect();
    let mut want: Vec<(String, String, String)> = expected
        .keys()
        .map(|(a, b)| (a.clone(), b.clone(), shared.to_string()))
        .collect();
    links.sort();
    want.sort();
    require(
        links == want,
        format!("{name}: service links parity mismatch"),
    )?;
    let transits = arr(&topology["fabric"], "transits");
    require(
        transits.len() == 1,
        format!("{name}: transits parity mismatch"),
    )?;
    let transit = &transits[0];
    let ends: std::collections::BTreeSet<&str> = [s(transit, "from_port"), s(transit, "to_port")]
        .into_iter()
        .collect();
    require(
        ends == ["DC/N/leaf/p0", "DC/N/leaf/p1"].into_iter().collect()
            && transit["resources"] == shared
            && transit["bidirectional"] == true,
        format!("{name}: transits parity mismatch"),
    )
}

fn build_onboarding_leaf_spine(scratch: &std::path::Path) -> Value {
    build_design(scratch, "onboarding-leaf-spine")
}

fn build_design(scratch: &std::path::Path, name: &str) -> Value {
    let root = repo_root();
    let graph = scratch.join("native.graph");
    ok(cli()
        .current_dir(&root)
        .arg("build")
        .arg(root.join("examples/designs").join(name).join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    term_doc(&graph)
}

fn must_fail(check: Check, wanted: &str, what: &str) {
    match check {
        Ok(()) => panic!("{what}: the analysis accepted a changed model"),
        Err(message) => assert!(
            message.contains(wanted),
            "{what}: refused with {message:?}, not {wanted:?}"
        ),
    }
}

#[test]
fn onboarding_leaf_spine_satisfies_its_parameter_formulas() {
    let dir = tempfile::tempdir().unwrap();
    let model = build_onboarding_leaf_spine(dir.path());
    compare("onboarding-leaf-spine", &model).unwrap();
}

#[test]
fn onboarding_leaf_spine_analysis_rejects_wrong_wiring_lengths_and_optics() {
    let dir = tempfile::tempdir().unwrap();
    let model = build_onboarding_leaf_spine(dir.path());
    compare("onboarding-leaf-spine", &model).unwrap();
    // A swapped cable, a longer cable and a removed cable.
    let mut swapped = model.clone();
    let connections = swapped["fabric"]["connections"].as_array_mut().unwrap();
    let (a, b) = (
        connections[0]["dst_path"].clone(),
        connections[1]["dst_path"].clone(),
    );
    connections[0]["dst_path"] = b;
    connections[1]["dst_path"] = a;
    must_fail(compare("onboarding-leaf-spine", &swapped), "parity", "swap");
    let mut longer = model.clone();
    let nm = longer["fabric"]["connections"][0]["length_nm"]
        .as_u64()
        .unwrap();
    longer["fabric"]["connections"][0]["length_nm"] = json!(nm + 1_000_000);
    must_fail(
        compare("onboarding-leaf-spine", &longer),
        "parity",
        "length",
    );
    let mut removed = model.clone();
    removed["fabric"]["connections"]
        .as_array_mut()
        .unwrap()
        .pop();
    must_fail(
        compare("onboarding-leaf-spine", &removed),
        "parity",
        "removed",
    );
    // Optics and device heights.
    let edits: [(&str, fn(&mut Value)); 5] = [
        ("no optics", |f| f["transceivers"] = json!([])),
        ("one optic lost", |f| {
            f["transceivers"].as_array_mut().unwrap().pop();
        }),
        ("rate", |f| {
            let rate = f["transceivers"][0]["capacity_bps"].as_u64().unwrap();
            f["transceivers"][0]["capacity_bps"] = json!(rate * 2);
        }),
        ("device height", |f| f["computes"][0]["height_u"] = json!(9)),
        ("switch height", |f| f["switches"][0]["height_u"] = json!(9)),
    ];
    for (label, edit) in edits {
        let mut changed = model.clone();
        edit(&mut changed["fabric"]);
        must_fail(compare("onboarding-leaf-spine", &changed), "parity", label);
    }
}

#[test]
fn onboarding_leaf_spine_rack_placement_analysis_rejects_overlap_and_overflow() {
    let dir = tempfile::tempdir().unwrap();
    let model = build_onboarding_leaf_spine(dir.path());
    compare("onboarding-leaf-spine", &model).unwrap();
    let mut by_rack = std::collections::BTreeMap::<String, Vec<String>>::new();
    for (path, placement) in model["fabric"]["device_rack_placements"]
        .as_object()
        .unwrap()
    {
        by_rack
            .entry(s(placement, "rack_path").to_owned())
            .or_default()
            .push(path.clone());
    }
    let shared = by_rack
        .values()
        .find(|paths| paths.len() > 1)
        .expect("a rack holding two devices");
    let (first, second) = (shared[0].clone(), shared[1].clone());
    let mut overlap = model.clone();
    let start = overlap["fabric"]["device_rack_placements"][&first]["start_u"].clone();
    overlap["fabric"]["device_rack_placements"][&second]["start_u"] = start;
    must_fail(
        compare_placement(&overlap),
        "overlaps another device",
        "overlap",
    );
    let mut overflow = model.clone();
    overflow["fabric"]["device_rack_placements"][&first]["start_u"] = json!(10_000);
    must_fail(
        compare_placement(&overflow),
        "outside rack capacity",
        "overflow",
    );
}

// ---------------------------------------------------------------------------------------------
// The rest of the former `examples/verilog/corpus.py` and `tests/verilog/test_corpus.py` model
// checks (RT-ARCH-1055): hdd-stream and lane-diversity-800g-1xmpo16 (flat-built or term-built;
// `term_doc` reads either), the synthetic parameter and reuse project, and every mutation the
// Python tests applied.
// ---------------------------------------------------------------------------------------------

/// Build a project folder; a failure returns the CLI's output.
fn build_folder(folder: &std::path::Path, out: &std::path::Path) -> Result<Value, String> {
    let graph = out.join("native.graph");
    let output = cli()
        .current_dir(repo_root())
        .arg("build")
        .arg(folder.join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    if !output.status.success() {
        return Err(format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(term_doc(&graph))
}

/// Native parameter/reuse fixture; no legacy translator is involved.
fn synthetic_project(folder: &std::path::Path) {
    fs::create_dir_all(folder).unwrap();
    fs::write(
        folder.join("design.v"),
        r#"
(* blackbox, rt_spec="test.host" *) module host(inout wire p); endmodule
(* rt_spec="test.rack" *) module rack #(parameter COUNT=2)(inout wire uplink);
    wire [15:0] p;
    switch16 leaf(.p(p));
    assign uplink = p[15];
    genvar i;
    for(i=0;i<COUNT;i=i+1) begin:hosts
        wire n; host host(.p(n)); fiber cable(.a(n),.b(p[i]));
    end
endmodule
(* blackbox, rt_spec="test.switch" *) module switch16(inout wire [15:0] p); endmodule
(* blackbox, rt_spec="test.fiber" *) module fiber(inout wire a,b); endmodule
module design; wire a,b; rack A(.uplink(a)); rack B(.uplink(b)); fiber cable(.a(a),.b(b)); endmodule
"#,
    )
    .unwrap();
    let fixed = |terminals: Vec<String>| {
        json!({"direction": "inout", "granularity": "link",
               "binding": {"kind": "fixed", "terminals": terminals}, "required": false})
    };
    let switch_terminals: Vec<Value> = (0..16)
        .map(|i| json!({"id": format!("p{i}"), "modes": [], "logical_index": i, "topology_direction": "fabric"}))
        .collect();
    let mut components = vec![
        json!({"id": "test.host", "revision": "1", "kind": "computer",
               "interfaces": {"p": fixed(vec!["nic0".into()])},
               "terminals": [{"id": "nic0", "modes": [], "logical_index": 0, "topology_direction": "up"}]}),
        json!({"id": "test.rack", "revision": "1", "kind": "rack"}),
        json!({"id": "test.switch", "revision": "1", "kind": "switch", "switch_tier": "leaf",
               "interfaces": {"p": fixed((0..16).map(|i| format!("p{i}")).collect())},
               "terminals": switch_terminals}),
        json!({"id": "test.fiber", "revision": "1", "kind": "cable",
               "interfaces": {"a": fixed(vec!["a".into()]), "b": fixed(vec!["b".into()])},
               "terminals": [{"id": "a", "modes": []}, {"id": "b", "modes": []}],
               "cable": {"medium": "fiber", "positions": {"literal": 2}, "fiber_strands": {"literal": 2}},
               "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}}}),
    ];
    for component in &mut components {
        if let Some(terminals) = component.get_mut("terminals").and_then(Value::as_array_mut) {
            for terminal in terminals {
                terminal["connector"] = json!("LcDuplex");
                terminal["modes"] = json!(["ethernet"]);
            }
        }
        component["modes"] =
            json!([{"id": "ethernet", "protocol": "ethernet", "rate_bps": null, "lanes": null}]);
        component["source"] = json!({"title": "Synthetic HDL regression",
                                     "reference": "verilog_onboarding.rs", "revision": "1"});
    }
    fs::write(
        folder.join("specifications.json"),
        serde_json::to_vec_pretty(
            &json!({"format": "computwin.specifications.v1", "components": components}),
        )
        .unwrap(),
    )
    .unwrap();
    fs::write(
        folder.join("design.json"),
        serde_json::to_vec_pretty(&json!({"format": "computwin.design.v1", "top": "design",
            "sources": ["design.v"], "specifications": ["specifications.json"],
            "constraints": ["constraints.tcl"]}))
        .unwrap(),
    )
    .unwrap();
    fs::write(folder.join("constraints.tcl"), "").unwrap();
}

fn edit_file(path: &std::path::Path, before: &str, after: &str) {
    let text = fs::read_to_string(path).unwrap();
    assert!(text.contains(before), "{before:?} is not in {path:?}");
    fs::write(path, text.replacen(before, after, 1)).unwrap();
}

fn compute_paths(model: &Value) -> Vec<String> {
    arr(&model["fabric"], "computes")
        .iter()
        .map(|c| s(c, "path").to_owned())
        .collect()
}

#[test]
fn hdd_stream_builds_and_satisfies_its_service_analysis() {
    let dir = tempfile::tempdir().unwrap();
    let model = build_design(dir.path(), "hdd-stream");
    compare("hdd-stream", &model).unwrap();
    assert_eq!(
        compute_paths(&model),
        ["DC/A/machine/host", "DC/B/machine/host"]
    );
}

#[test]
fn lane_diversity_breakout_ratio_survives_the_build() {
    let dir = tempfile::tempdir().unwrap();
    let model = build_design(dir.path(), "lane-diversity-800g-1xmpo16");
    compare("lane-diversity-800g-1xmpo16", &model).unwrap();
}

#[test]
fn parameter_change_changes_the_lowered_design() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("project");
    synthetic_project(&folder);
    let before = build_folder(&folder, &dir.path().join("before")).unwrap();
    assert_eq!(arr(&before["fabric"], "computes").len(), 4);
    edit_file(
        &folder.join("design.v"),
        "parameter COUNT=2",
        "parameter COUNT=3",
    );
    let model = build_folder(&folder, &dir.path().join("after")).unwrap();
    assert_eq!(arr(&model["fabric"], "computes").len(), 6);
    assert!(compute_paths(&model).contains(&"A/hosts[2]/host".to_owned()));
}

#[test]
fn template_parameter_override_is_instance_specific() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("project");
    synthetic_project(&folder);
    edit_file(&folder.join("design.v"), "rack A(", "rack #(.COUNT(3)) A(");
    let paths = compute_paths(&build_folder(&folder, &dir.path().join("output")).unwrap());
    assert_eq!(paths.iter().filter(|p| p.starts_with("A/")).count(), 3);
    assert_eq!(paths.iter().filter(|p| p.starts_with("B/")).count(), 2);
}

#[test]
fn distinct_modules_sharing_component_facts_keep_distinct_composition() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("project");
    synthetic_project(&folder);
    let path = folder.join("design.v");
    let text = fs::read_to_string(&path).unwrap();
    let start = text.find("(* rt_spec=\"test.rack\" *)").unwrap();
    let end = start + text[start..].find("endmodule").unwrap() + "endmodule".len();
    let alternate = text[start..end]
        .replace("module rack", "module expanded_rack")
        .replace("COUNT=2", "COUNT=3");
    fs::write(
        &path,
        format!("{}{alternate}", text.replace("rack A(", "expanded_rack A(")),
    )
    .unwrap();
    let paths = compute_paths(&build_folder(&folder, &dir.path().join("output")).unwrap());
    assert_eq!(paths.iter().filter(|p| p.starts_with("A/")).count(), 3);
    assert_eq!(paths.iter().filter(|p| p.starts_with("B/")).count(), 2);
}

#[test]
fn missing_specification_unbound_constraint_and_unknown_fact_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("project");
    synthetic_project(&folder);
    let spec_path = folder.join("specifications.json");
    let mut spec: Value = serde_json::from_slice(&fs::read(&spec_path).unwrap()).unwrap();
    spec["components"].as_array_mut().unwrap().remove(0);
    fs::write(&spec_path, serde_json::to_vec(&spec).unwrap()).unwrap();
    let message = build_folder(&folder, &dir.path().join("a")).unwrap_err();
    assert!(message.contains("specification"), "{message}");

    let folder = dir.path().join("project-b");
    synthetic_project(&folder);
    fs::write(
        folder.join("constraints.tcl"),
        "set_property RT_POSITION_MM {1 2 3} [get_cells missing]\n",
    )
    .unwrap();
    let message = build_folder(&folder, &dir.path().join("b")).unwrap_err();
    assert!(
        message.contains("requires at least one target"),
        "{message}"
    );

    let folder = dir.path().join("project-c");
    synthetic_project(&folder);
    edit_file(
        &folder.join("design.v"),
        "rt_spec=\"test.host\"",
        "rt_spec=\"test.host\", rt_gpu_count=8",
    );
    let message = build_folder(&folder, &dir.path().join("c")).unwrap_err();
    assert!(
        message.contains("rt_gpu_count")
            || message.contains("unsupported")
            || message.contains("unknown"),
        "{message}"
    );
}

#[test]
fn hdd_stream_wiring_is_authored_in_verilog() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("project");
    fs::create_dir(&folder).unwrap();
    let original = repo_root().join("examples/designs/hdd-stream");
    for name in ["design.v", "constraints.tcl", "specifications.json"] {
        fs::copy(original.join(name), folder.join(name)).unwrap();
    }
    let library =
        fs::read_to_string(repo_root().join("libraries/devices/service_machines.v")).unwrap();
    assert!(library.contains("uplink_A(.a(n0),.b(p0))"));
    fs::write(
        folder.join("service.v"),
        library
            .replace("uplink_A(.a(n0),.b(p0))", "uplink_A(.a(n0),.b(p1))")
            .replace("uplink_B(.a(n1),.b(p1))", "uplink_B(.a(n1),.b(p0))"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    manifest.as_object_mut().unwrap().remove("library_dirs");
    manifest["sources"]
        .as_array_mut()
        .unwrap()
        .push(json!("service.v"));
    fs::write(
        folder.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let model = build_folder(&folder, &dir.path().join("output")).unwrap();
    assert_eq!(
        model["fabric"]["connections"][0]["dst_path"],
        "DC/N/leaf/p1"
    );
    must_fail(
        compare("hdd-stream", &model),
        "connections parity",
        "rewired",
    );
}

#[test]
fn breakout_oracle_rejects_changed_capacity_face_and_lane_ratio() {
    let dir = tempfile::tempdir().unwrap();
    let name = "lane-diversity-800g-1xmpo16";
    let model = build_design(dir.path(), name);
    compare(name, &model).unwrap();
    let owner = model["fabric"]["computes"][0]["path"].clone();
    for (field, value) in [
        ("capacity_bps", json!(100_000_000_000u64)),
        ("connector_types", json!(["LcDuplex"])),
        ("connector_lane_ports", json!([[]])),
    ] {
        let mut changed = model.clone();
        let optic = changed["fabric"]["transceivers"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|t| t["device_path"] == owner)
            .unwrap();
        optic[field] = value;
        must_fail(compare(name, &changed), "parity", field);
    }
}

#[test]
fn panel_breakout_ratio_remains_a_string_and_tampering_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let name = "lane-diversity-800g-1xmpo16";
    let mut model = build_design(dir.path(), name);
    compare(name, &model).unwrap();
    let panel = model["fabric"]["panels"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|p| p["wiring"].is_object())
        .unwrap();
    assert_eq!(panel["wiring"], json!({"type": "breakout", "ratio": "1:8"}));
    // YAML 1.1 used to misread 1:8 as 68. JSON and native models retain the original string,
    // and the parity oracle rejects that mutation.
    panel["wiring"]["ratio"] = json!(68);
    must_fail(compare(name, &model), "panels parity", "ratio");
}

#[test]
fn analysis_rejects_wrong_wiring_lengths_optics_and_service_topologies() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["lane-diversity-800g-1xmpo16", "hdd-stream"] {
        let scratch = dir.path().join(name);
        fs::create_dir(&scratch).unwrap();
        let model = build_design(&scratch, name);
        compare(name, &model).unwrap();
        let mut swapped = model.clone();
        let connections = swapped["fabric"]["connections"].as_array_mut().unwrap();
        let (a, b) = (
            connections[0]["dst_path"].clone(),
            connections[1]["dst_path"].clone(),
        );
        connections[0]["dst_path"] = b;
        connections[1]["dst_path"] = a;
        must_fail(compare(name, &swapped), "parity", "swap");
        let mut longer = model.clone();
        let nm = longer["fabric"]["connections"][0]["length_nm"]
            .as_u64()
            .unwrap();
        longer["fabric"]["connections"][0]["length_nm"] = json!(nm + 1_000_000);
        must_fail(compare(name, &longer), "parity", "length");
        let mut removed = model.clone();
        removed["fabric"]["connections"]
            .as_array_mut()
            .unwrap()
            .pop();
        must_fail(compare(name, &removed), "parity", "removed");
    }
    let name = "lane-diversity-800g-1xmpo16";
    let scratch = dir.path().join("optics");
    fs::create_dir(&scratch).unwrap();
    let model = build_design(&scratch, name);
    let edits: [(&str, fn(&mut Value)); 5] = [
        ("no optics", |f| f["transceivers"] = json!([])),
        ("one optic lost", |f| {
            f["transceivers"].as_array_mut().unwrap().pop();
        }),
        ("rate", |f| {
            let rate = f["transceivers"][0]["capacity_bps"].as_u64().unwrap();
            f["transceivers"][0]["capacity_bps"] = json!(rate * 2);
        }),
        ("device height", |f| f["computes"][0]["height_u"] = json!(9)),
        ("switch height", |f| f["switches"][0]["height_u"] = json!(9)),
    ];
    for (label, edit) in edits {
        let mut changed = model.clone();
        edit(&mut changed["fabric"]);
        must_fail(compare(name, &changed), "parity", label);
    }
    let scratch = dir.path().join("hdd-again");
    fs::create_dir(&scratch).unwrap();
    let hdd = build_design(&scratch, "hdd-stream");
    let mut invented = hdd.clone();
    invented["fabric"]["transceivers"]
        .as_array_mut()
        .unwrap()
        .push(json!({"bind_port": "x", "capacity_bps": 1}));
    must_fail(
        compare("hdd-stream", &invented),
        "optics parity",
        "invented optic",
    );
    let mut ported = hdd.clone();
    ported["fabric"]["internal_topology"]["instances"][0]["topology"]["components"][0]["ports"]
        .as_array_mut()
        .unwrap()
        .pop();
    must_fail(compare("hdd-stream", &ported), "components parity", "ports");
    let edits: [(&str, fn(&mut Value)); 3] = [
        ("resource", |f| {
            f["internal_topology"]["instances"][0]["topology"]["resources"][0]
                ["capacity_bytes_per_second"] = json!(1)
        }),
        ("link", |f| {
            f["internal_topology"]["instances"][1]["topology"]["links"][0]["from"]["component"] =
                json!("missing")
        }),
        ("fabric", |f| {
            f["internal_topology"]["fabric"]["resources"][0]["capacity_bytes_per_second"] = json!(1)
        }),
    ];
    for (label, edit) in edits {
        let mut changed = hdd.clone();
        edit(&mut changed["fabric"]);
        let message = compare("hdd-stream", &changed).expect_err(label);
        assert!(
            message.contains("parity") || message.contains("share one"),
            "{label}: {message}"
        );
    }
}
