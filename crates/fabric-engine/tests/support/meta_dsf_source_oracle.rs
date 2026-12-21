use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
#[path = "installed_optics.rs"]
mod installed_optics;
#[path = "source_port_directions.rs"]
mod source_port_directions;
// Explicit test-only translation of this source family's authored instance names.
pub fn mapped(path: &str) -> String {
    path.split('.')
        .map(|part| {
            for (prefix, pattern) in [
                ("LEAF_RACK_", "leaf_racks"),
                ("RACK_", "racks"),
                ("ROW_", "rows"),
                ("PLANE_", "planes"),
                ("node", "nodes"),
                ("leaf", "leaves"),
                ("spine", "spines"),
            ] {
                if let Some(index) = part.strip_prefix(prefix) {
                    if index.parse::<usize>().is_ok() {
                        let member = match pattern {
                            "rows" => "row",
                            "planes" => "plane",
                            _ => "unit",
                        };
                        return format!("{pattern}[{index}]/{member}");
                    }
                }
            }
            match part {
                "SPINE_ROW" => "spine_row",
                "pp1" => "patch/pp1",
                "SPINE_RACK_0" => "rack",
                other => other,
            }
            .to_owned()
        })
        .collect::<Vec<_>>()
        .join("/")
}

pub fn connections(
    f: &fabric_model::FabricDef,
    original: bool,
) -> BTreeSet<(String, String, fabric_model::Length, u16, String)> {
    f.connections
        .iter()
        .map(|c| {
            let mut ends = [c.src_path.clone(), c.dst_path.clone()];
            if original {
                ends = ends.map(|p| mapped(&p));
            }
            ends.sort();
            (
                ends[0].clone(),
                ends[1].clone(),
                c.length_nm.unwrap(),
                c.positions,
                serde_json::to_string(&c.medium).unwrap(),
            )
        })
        .collect()
}

fn placements(f: &fabric_model::FabricDef, s: &Value) -> BTreeMap<String, (String, u32, u32)> {
    let mut expected = BTreeMap::new();
    for rack in &f.racks {
        let elevation = &s["rack_elevations"][rack.template.as_deref().unwrap()];
        for layout in elevation["layout"].as_array().unwrap() {
            let height = layout["h"].as_u64().unwrap() as u32;
            let first = layout["u"].as_u64().unwrap() as u32;
            let count = layout["n"].as_u64().unwrap() as u32;
            let capacity = elevation["rack_units"].as_u64().unwrap() as u32;
            let component = layout["c"].as_str().unwrap();
            let prefix = match component {
                "compute_tray" => "node",
                "leaf_switch" => "leaf",
                "spine_switch" => "spine",
                "patch_panel" => "pp",
                _ => panic!("unexpected component {component}"),
            };
            for i in 0..count {
                let u = if elevation["top_down"].as_bool().unwrap() {
                    capacity - (first + i * height) - height + 2
                } else {
                    first + i * height
                };
                let name = if component == "patch_panel" {
                    assert_eq!(count, 1);
                    "pp1".to_owned()
                } else {
                    format!("{prefix}{i}")
                };
                expected.insert(
                    mapped(&format!("{}.{name}", rack.id)),
                    (mapped(&rack.id), u, height),
                );
            }
        }
    }
    expected
}

pub fn assert_model(
    source: &fabric_model::FabricDef,
    structure: &Value,
    f: &fabric_model::FabricDef,
) {
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    assert_eq!(
        (
            f.computes.len(),
            f.switches.len(),
            f.racks.len(),
            f.panels.len(),
            f.connections.len(),
            view.cables.len(),
            f.transceivers.len()
        ),
        (256, 48, 44, source.panels.len(), 4096, 4096, 8192)
    );
    assert_eq!(f.required_reachability_domains.len(), 8);
    for plane in 0..8 {
        let expected: BTreeSet<_> = source
            .computes
            .iter()
            .map(|c| mapped(&format!("{}.nic{plane}", c.path)))
            .collect();
        let actual: BTreeSet<_> = f.required_reachability_domains[&format!("domain:plane{plane}")]
            .iter()
            .cloned()
            .collect();
        assert_eq!(actual, expected, "exact plane {plane} membership");
    }
    installed_optics::assert_source_optics(source, f, mapped);
    source_port_directions::assert_source_port_directions(source, f, mapped);
    let computes: BTreeMap<_, _> = f.computes.iter().map(|c| (c.path.as_str(), c)).collect();
    for old in &source.computes {
        let c = computes[mapped(&old.path).as_str()];
        assert_eq!(
            (
                c.num_nics,
                c.num_nvlink_ports,
                c.height_u,
                serde_json::to_value(&c.part).unwrap()
            ),
            (
                old.num_nics,
                old.num_nvlink_ports,
                old.height_u,
                serde_json::to_value(&old.part).unwrap()
            )
        );
        assert!(c.position_3d.is_none());
    }
    let switches: BTreeMap<_, _> = f.switches.iter().map(|c| (c.path.as_str(), c)).collect();
    for old in &source.switches {
        let c = switches[mapped(&old.path).as_str()];
        assert_eq!(
            (
                &c.tier,
                c.num_ports,
                c.height_u,
                serde_json::to_value(&c.part).unwrap()
            ),
            (
                &old.tier,
                old.num_ports,
                old.height_u,
                serde_json::to_value(&old.part).unwrap()
            )
        );
        assert!(c.position_3d.is_none());
    }
    for old in &source.panels {
        let p = f.panels.iter().find(|p| p.id == mapped(&old.id)).unwrap();
        assert_eq!(p.rack_id, mapped(&old.rack_id));
        assert_eq!(p.positions, old.positions);
        assert_eq!(p.height_u, old.height_u);
        assert_eq!(p.connector_type, old.connector_type);
        assert_eq!(p.wiring, old.wiring);
        assert_eq!(p.row_layout, old.row_layout);
        assert_eq!(
            p.front_ports.as_ref().unwrap(),
            &(0..64)
                .map(|i| format!("{}/f{i}", p.id))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            p.back_ports.as_ref().unwrap(),
            &(0..64)
                .map(|i| format!("{}/b{i}", p.id))
                .collect::<Vec<_>>()
        );
        assert!(p.geometry.is_none() && p.position_3d.is_none() && p.part.is_none());
        assert!(
            f.connections
                .iter()
                .all(|c| !c.src_path.starts_with(&p.id) && !c.dst_path.starts_with(&p.id)),
            "unused panel must not synthesize physical links"
        );
    }
    assert_eq!(connections(source, true), connections(f, false));
    let mut changed = source.clone();
    changed.connections[0].dst_path = changed.connections[1].dst_path.clone();
    assert_ne!(
        connections(&changed, true),
        connections(f, false),
        "same-count endpoint mutation must be detected"
    );
    let hierarchy = |f: &fabric_model::FabricDef, old: bool| {
        f.graph_hierarchy
            .iter()
            .map(|n| {
                let map = |s: &str| if old { mapped(s) } else { s.to_owned() };
                (
                    map(&n.path),
                    (
                        serde_json::to_string(&n.kind).unwrap(),
                        n.parent_path.as_deref().map(map),
                    ),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    assert_eq!(hierarchy(source, true), hierarchy(f, false));
    for old in &source.racks {
        let rack = f.racks.iter().find(|r| r.id == mapped(&old.id)).unwrap();
        assert_eq!(rack.row, old.row.as_deref().map(mapped));
        let a = rack.position_3d.as_ref().unwrap();
        let b = old.position_3d.as_ref().unwrap();
        for (a, b) in [(a.x, b.x), (a.y, b.y), (a.z, b.z)] {
            assert!((a - b).abs() < 1e-9);
        }
    }
    let expected = placements(source, structure);
    let actual = f
        .device_rack_placements
        .iter()
        .map(|(id, p)| (id.clone(), (p.rack_path.clone(), p.start_u, p.height_u)))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(actual, expected);
    let mut flipped = structure.clone();
    flipped["rack_elevations"]["compute_rack"]["top_down"] = false.into();
    assert_ne!(
        placements(source, &flipped),
        actual,
        "orientation mutation must change elevation oracle"
    );
    let bindings: BTreeMap<_, _> = view
        .connectors
        .iter()
        .filter_map(|c| c.bind_port.as_deref().map(|p| (c.id.to_string(), p)))
        .collect();
    let physical = view
        .cables
        .iter()
        .map(|c| {
            let mut ends = [
                bindings[c.connector_a.to_string().as_str()].to_owned(),
                bindings[c.connector_b.to_string().as_str()].to_owned(),
            ];
            ends.sort();
            (
                ends[0].clone(),
                ends[1].clone(),
                fabric_model::numeric::positive_exact_length(c.length_m.unwrap()).unwrap(),
                c.strand_count,
                serde_json::to_string(&c.medium).unwrap(),
            )
        })
        .collect::<BTreeSet<_>>();
    assert_eq!(physical, connections(source, true));
}
