#![cfg(feature = "verilog")]
//! RT-ARCH-122 / RT-ARCH-809: the shipped minimal leaf/spine HDL is verified by analysis. Its
//! devices, links and cable facts are written below as formulas of the design's parameters
//! (hosts, leaves, links per leaf-spine pair, cable lengths), checked with the shared tier
//! analysis and the product's validation and graph reachability; no saved expansion is read.
//! A one-endpoint HDL mutation must change exactly one link, and wrong designs are rejected.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[path = "support/tier_wiring.rs"]
mod tier_wiring;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

// The design's parameters (examples/designs/minimal-leaf-spine/design.v).
const HOSTS: usize = 8;
const LEAVES: usize = 2;
const SPINES: usize = 1;
const LINKS_PER_PAIR: usize = 4;
const HOST_MM: u64 = 2000;
const UPLINK_MM: u64 = 8000;
/// Leaf uplinks use the upper half of a 16-port leaf.
const UPLINK_BASE: usize = 8;

fn hosts_per_leaf() -> usize {
    HOSTS / LEAVES
}
fn leaf(l: usize) -> &'static str {
    ["leaf_a", "leaf_b"][l]
}

/// Host `i` attaches to leaf `i / hosts_per_leaf` at its port `i % hosts_per_leaf`; leaf `l`
/// uplink `j` (leaf port `UPLINK_BASE + j`) goes to spine port `l * LINKS_PER_PAIR + j`.
fn formula_links() -> Vec<([String; 2], u64)> {
    let mut links = Vec::new();
    for i in 0..HOSTS {
        links.push((
            [
                format!("hosts[{i}]/server/nic0"),
                format!("{}/p{}", leaf(i / hosts_per_leaf()), i % hosts_per_leaf()),
            ],
            HOST_MM,
        ));
    }
    for l in 0..LEAVES {
        for j in 0..LINKS_PER_PAIR {
            links.push((
                [
                    format!("{}/p{}", leaf(l), UPLINK_BASE + j),
                    format!("spine/p{}", l * LINKS_PER_PAIR + j),
                ],
                UPLINK_MM,
            ));
        }
    }
    for (ends, _) in &mut links {
        ends.sort();
    }
    links
}

fn host_rule(host_port: &str, leaf_device: &str) -> bool {
    let i: usize = host_port
        .strip_prefix("hosts[")
        .unwrap()
        .split(']')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    leaf_device == leaf(i / hosts_per_leaf())
}

fn expect() -> tier_wiring::Expect {
    tier_wiring::Expect {
        hosts: HOSTS,
        switches: BTreeMap::from([("leaf", LEAVES), ("spine", SPINES)]),
        links: BTreeMap::from([
            (("host", "leaf"), HOSTS),
            (("leaf", "spine"), LEAVES * LINKS_PER_PAIR),
        ]),
        degree: BTreeMap::from([
            (("host", "leaf"), 1),
            (("leaf", "host"), hosts_per_leaf()),
            (("leaf", "spine"), SPINES * LINKS_PER_PAIR),
            (("spine", "leaf"), LEAVES * LINKS_PER_PAIR),
        ]),
        full_bipartite: BTreeMap::from([(("leaf", "spine"), LINKS_PER_PAIR)]),
        radix: BTreeMap::from([("leaf", 16), ("spine", 16)]),
        positions: Some(2),
        length_mm: BTreeMap::from([(("host", "leaf"), HOST_MM), (("leaf", "spine"), UPLINK_MM)]),
        panels: Some(0),
        host_rule: Some(|port, leaf| host_rule(port, leaf)),
        host_direction: Some(fabric_model::PortDirection::Up),
        ..Default::default()
    }
}

/// The exact logical links of the formula, as the exact-port set the built model must equal.
fn exact_link_violations(f: &fabric_model::FabricDef) -> Vec<String> {
    let want: BTreeSet<_> = formula_links()
        .into_iter()
        .map(|(ends, mm)| (ends, 2u16, fabric_model::Length::from_nm(mm * 1_000_000)))
        .collect();
    let got: BTreeSet<_> = f
        .connections
        .iter()
        .map(|c| {
            let mut ends = [c.src_path.clone(), c.dst_path.clone()];
            ends.sort();
            (ends, c.positions, c.length_nm.unwrap())
        })
        .collect();
    if want == got {
        Vec::new()
    } else {
        vec![format!(
            "links differ: missing {:?}, extra {:?}",
            want.difference(&got).next(),
            got.difference(&want).next()
        )]
    }
}

fn copied() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let dir = root().join("examples/designs/minimal-leaf-spine");
    fs::create_dir(tmp.path().join("lib")).unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(dir.join(file), tmp.path().join(file)).unwrap();
    }
    for library in ["devices/fabric.v", "topologies/leaf_spine.v"] {
        fs::copy(
            root().join("libraries").join(library),
            tmp.path()
                .join("lib")
                .join(library.rsplit('/').next().unwrap()),
        )
        .unwrap();
    }
    fs::copy(
        root().join("specifications/illustrative.json"),
        tmp.path().join("spec.json"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(dir.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    manifest["specifications"] = serde_json::json!(["spec.json"]);
    fs::write(
        tmp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    tmp
}

/// Exact fixture relocation only: every attributed document must be one of
/// the files copied above, and its hash must equal both original and copy bytes.
fn rebase_copied_origins(
    fabric: &fabric_model::FabricDef,
    directory: &Path,
) -> Result<fabric_model::FabricDef, String> {
    let paths = [
        (
            "design.v",
            "examples/designs/minimal-leaf-spine/design.v",
            "design.v",
        ),
        (
            "constraints.tcl",
            "examples/designs/minimal-leaf-spine/constraints.tcl",
            "constraints.tcl",
        ),
        (
            "lib/fabric.v",
            "libraries/devices/fabric.v",
            "../../../libraries/devices/fabric.v",
        ),
        (
            "lib/leaf_spine.v",
            "libraries/topologies/leaf_spine.v",
            "../../../libraries/topologies/leaf_spine.v",
        ),
        (
            "spec.json",
            "specifications/illustrative.json",
            "../../../specifications/illustrative.json",
        ),
    ];
    let mut correspondence = BTreeMap::new();
    for (copy_label, original, original_label) in paths {
        let copy = directory
            .join(copy_label)
            .canonicalize()
            .map_err(|e| e.to_string())?;
        let original = root()
            .join(original)
            .canonicalize()
            .map_err(|e| e.to_string())?;
        let copied_bytes = fs::read(&copy).map_err(|e| e.to_string())?;
        if copied_bytes != fs::read(&original).map_err(|e| e.to_string())? {
            return Err("fixture copy differs from its exact original".into());
        }
        correspondence.insert(
            copy_label.to_owned(),
            (
                original_label.to_owned(),
                format!("{:x}", Sha256::digest(copied_bytes)),
            ),
        );
    }
    let mut rebased = fabric.clone();
    let origins = rebased
        .source_origins
        .as_mut()
        .ok_or("missing source origins")?;
    origins.validate()?;
    for document in &mut origins.documents {
        let (path, hash) = correspondence
            .get(&document.path)
            .ok_or("unmapped source document")?;
        if document.sha256 != *hash {
            return Err("source document hash differs from exact fixture bytes".into());
        }
        document.path = path.clone();
    }
    origins.validate()?;
    Ok(rebased)
}

type Links = BTreeSet<([String; 2], u16, fabric_model::Length, String)>;
type Segments = BTreeSet<([String; 2], String, u64, String)>;

fn links_of(f: &fabric_model::FabricDef) -> Links {
    f.connections
        .iter()
        .map(|c| {
            let mut ends = [c.src_path.clone(), c.dst_path.clone()];
            ends.sort();
            (
                ends,
                c.positions,
                c.length_nm.unwrap(),
                serde_json::to_string(&c.medium).unwrap(),
            )
        })
        .collect()
}

/// Every physical cable is one mated connector pair bound to two device ports.
fn segments_of(f: &fabric_model::FabricDef) -> Segments {
    let mut groups: BTreeMap<String, Vec<&fabric_model::ConnectorDef>> = BTreeMap::new();
    for c in &f.connectors {
        groups
            .entry(c.mate_key.clone().expect("every connector is mated"))
            .or_default()
            .push(c);
    }
    groups
        .values()
        .map(|pair| {
            assert_eq!(pair.len(), 2, "a cable has exactly two connectors");
            let (a, b) = (pair[0], pair[1]);
            assert_eq!(a.length_m, b.length_m);
            assert_eq!(a.connector_type, b.connector_type);
            assert_eq!(a.medium, b.medium);
            let bind = |c: &fabric_model::ConnectorDef| c.bind_port.clone().unwrap();
            let mut ends = [bind(a), bind(b)];
            ends.sort();
            (
                ends,
                a.connector_type.clone(),
                (a.length_m.unwrap() * 1000.0).round() as u64,
                serde_json::to_string(&a.medium).unwrap(),
            )
        })
        .collect()
}

fn formula_model() -> (Links, Segments) {
    let medium = "\"fiber\"".to_owned();
    let links = formula_links()
        .into_iter()
        .map(|(ends, mm)| {
            (
                ends,
                2u16,
                fabric_model::Length::from_nm(mm * 1_000_000),
                medium.clone(),
            )
        })
        .collect();
    let segments = formula_links()
        .into_iter()
        .map(|(ends, mm)| (ends, "LcDuplex".to_owned(), mm, medium.clone()))
        .collect();
    (links, segments)
}

struct MinimalModel {
    stored: fabric_engine::model_store::StoredModel,
    fabric: fabric_model::FabricDef,
}

fn build_minimal(entry: &Path) -> MinimalModel {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir().unwrap();
    physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false)
        .unwrap_or_else(|e| panic!("native minimal leaf/spine {}: {e:#}", entry.display()));
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let fabric = stored.fabric().unwrap();
    MinimalModel { stored, fabric }
}

#[test]
fn shipped_minimal_fabric_satisfies_its_parameter_derived_structure() {
    let copied = copied();
    let native = build_minimal(&copied.path().join("design.v"));
    // Formula structure, exact port wiring, product analyses, and every generic wrong design
    // (removed link, swapped endpoints, wrong role, missing port) rejected.
    tier_wiring::assert_verified_with(
        "minimal leaf/spine",
        &native.stored,
        &expect(),
        &exact_link_violations,
    );
    // The built links and connector bindings are exactly the formulas'.
    let (links, segments) = formula_model();
    assert_eq!(
        links_of(&native.fabric),
        links,
        "logical links and cable facts"
    );
    assert_eq!(segments_of(&native.fabric), segments, "connector bindings");
    // Exact source roles: NICs are Up while switch ports are Fabric ports.
    assert!(native
        .fabric
        .switches
        .iter()
        .flat_map(|s| &s.ports)
        .all(|p| p.direction == fabric_model::PortDirection::Fabric));
    // A wrong switch port role is not hidden by correct wiring.
    let mut wrong_switch = native.fabric.clone();
    wrong_switch.switches[0].ports[0].direction = fabric_model::PortDirection::Down;
    assert!(wrong_switch
        .switches
        .iter()
        .flat_map(|s| &s.ports)
        .any(|p| p.direction != fabric_model::PortDirection::Fabric));
    assert_eq!(links_of(&wrong_switch), links);

    // Native output also carries authored cable identities and exact mode rates.
    assert!(native
        .fabric
        .connections
        .iter()
        .all(|c| c.cable_name.is_some()));
    assert!(
        fabric_engine::term_graph::link_configurations(&native.stored)
            .unwrap()
            .iter()
            .all(|c| c.rate_bps == Some(100_000_000_000))
    );
    // The HDL authors no racks, optics or positions; none are invented.
    assert!(native.fabric.racks.is_empty());
    assert!(native.fabric.device_rack_placements.is_empty());
    assert!(native.fabric.transceivers.is_empty());
    assert!(native
        .fabric
        .computes
        .iter()
        .all(|d| d.position_3d.is_none()));
    assert!(native
        .fabric
        .switches
        .iter()
        .all(|d| d.position_3d.is_none()));
    assert!(native
        .fabric
        .connectors
        .iter()
        .all(|c| c.position.is_none()));
    // The shipped example project builds the same model as its copy.
    let shipped = build_minimal(&root().join("examples/designs/minimal-leaf-spine/design.v"));
    let rebased = rebase_copied_origins(&native.fabric, copied.path()).unwrap();
    assert_eq!(
        serde_json::to_value(&shipped.fabric).unwrap(),
        serde_json::to_value(&rebased).unwrap()
    );
    let mut wrong_path = native.fabric.clone();
    wrong_path.source_origins.as_mut().unwrap().documents[0].path = "unmapped.v".into();
    assert_eq!(
        rebase_copied_origins(&wrong_path, copied.path()).unwrap_err(),
        "unmapped source document"
    );
    let mut wrong_hash = native.fabric.clone();
    wrong_hash.source_origins.as_mut().unwrap().documents[0].sha256 = "0".repeat(64);
    assert_eq!(
        rebase_copied_origins(&wrong_hash, copied.path()).unwrap_err(),
        "source document hash differs from exact fixture bytes"
    );
    let mut wrong_reference = rebased;
    let origins = wrong_reference.source_origins.as_mut().unwrap();
    assert!(origins.documents.len() >= 2);
    origins.locations[0].document = (origins.locations[0].document + 1) % 2;
    assert_ne!(
        serde_json::to_value(&shipped.fabric).unwrap(),
        serde_json::to_value(&wrong_reference).unwrap()
    );
}

#[test]
fn one_endpoint_mutation_changes_exactly_one_link() {
    let (expected_links, expected_segments) = formula_model();
    let copied = copied();
    let path = copied.path().join("design.v");
    let text = fs::read_to_string(&path).unwrap();
    let from = "assign leaf_uplinks = {leaf1[11:8],leaf0[11:8]};";
    assert!(text.contains(from));
    fs::write(
        &path,
        text.replace(
            from,
            "assign leaf_uplinks = {leaf1[11:8],leaf0[12],leaf0[10:8]};",
        ),
    )
    .unwrap();
    let mutated = build_minimal(&path);
    // The formula-based analysis rejects the mutated design as well.
    assert!(!exact_link_violations(&mutated.fabric).is_empty());
    let actual = links_of(&mutated.fabric);
    let moved = |ends: [&str; 2]| {
        let mut ends = [ends[0].to_owned(), ends[1].to_owned()];
        ends.sort();
        (
            ends,
            2u16,
            fabric_model::Length::from_cm(800).unwrap(),
            "\"fiber\"".to_owned(),
        )
    };
    assert_eq!(
        expected_links
            .difference(&actual)
            .cloned()
            .collect::<Vec<_>>(),
        [moved(["leaf_a/p11", "spine/p3"])]
    );
    assert_eq!(
        actual
            .difference(&expected_links)
            .cloned()
            .collect::<Vec<_>>(),
        [moved(["leaf_a/p12", "spine/p3"])]
    );
    let segment = |ends: [&str; 2]| {
        let mut ends = [ends[0].to_owned(), ends[1].to_owned()];
        ends.sort();
        (ends, "LcDuplex".to_owned(), 8000u64, "\"fiber\"".to_owned())
    };
    let segments = segments_of(&mutated.fabric);
    assert_eq!(
        expected_segments
            .difference(&segments)
            .cloned()
            .collect::<Vec<_>>(),
        [segment(["leaf_a/p11", "spine/p3"])]
    );
    assert_eq!(
        segments
            .difference(&expected_segments)
            .cloned()
            .collect::<Vec<_>>(),
        [segment(["leaf_a/p12", "spine/p3"])]
    );
}
