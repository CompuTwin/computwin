//! Independent original-template oracle. Never reads native constraints or output.
use fabric_model::{FabricDef, RackPlacement};
use serde_json::Value;
use std::collections::BTreeMap;

pub fn source_rack_placements(
    source: &FabricDef,
    structure: &Value,
    map: impl Fn(&str) -> String,
) -> BTreeMap<String, RackPlacement> {
    let mut placements = BTreeMap::new();
    for rack in &source.racks {
        let template = &structure["templates"][rack.template.as_ref().unwrap()];
        let capacity = template["rack_units"].as_u64().unwrap() as u32;
        let Some(elevation) = template["elevation_ref"].as_str() else {
            // Slotless templates: the original expansion is the only placement authority.
            for child in template["children"].as_array().unwrap() {
                let count = child["count"].as_u64().unwrap_or(1) as u32;
                for index in 0..count {
                    let name = child["name"]
                        .as_str()
                        .unwrap()
                        .replace("{i}", &index.to_string());
                    let path = format!("{}.{}", rack.id, name);
                    let (y, height_u) = expanded(source, &path);
                    let base = rack.position_3d.unwrap().y;
                    let offset = (y - base) / RACK_UNIT_M;
                    assert!(
                        (offset - offset.round()).abs() < 1e-6,
                        "{path} is off the U grid"
                    );
                    let start_u = offset.round() as u32 + 1;
                    assert!(start_u > 0 && height_u > 0 && start_u + height_u <= capacity + 1);
                    assert!(placements
                        .insert(
                            map(&path),
                            RackPlacement {
                                rack_path: map(&rack.id),
                                start_u,
                                height_u,
                            }
                        )
                        .is_none());
                }
            }
            continue;
        };
        let elevation = &structure["rack_elevations"][elevation];
        let top_down = elevation["top_down"].as_bool().unwrap();
        for child in template["children"].as_array().unwrap() {
            let slot = child["slot_u"].as_u64().unwrap() as u32;
            let height = child["slot_h"].as_u64().unwrap() as u32;
            let count = child["count"].as_u64().unwrap_or(1) as u32;
            for index in 0..count {
                let authored = slot + index * height;
                assert!(authored > 0 && height > 0 && authored + height <= capacity + 1);
                let start_u = if top_down {
                    capacity + 2 - authored - height
                } else {
                    authored
                };
                let name = child["name"]
                    .as_str()
                    .unwrap()
                    .replace("{i}", &index.to_string());
                assert!(placements
                    .insert(
                        map(&format!("{}.{}", rack.id, name)),
                        RackPlacement {
                            rack_path: map(&rack.id),
                            start_u,
                            height_u: height,
                        }
                    )
                    .is_none());
            }
        }
    }
    placements
}

/// Original expanded rack-unit pitch in metres.
const RACK_UNIT_M: f64 = 0.044;

fn expanded(source: &FabricDef, path: &str) -> (f64, u32) {
    let compute = source
        .computes
        .iter()
        .find(|d| d.path == path)
        .map(|d| (d.position_3d, d.height_u));
    let switch = source
        .switches
        .iter()
        .find(|d| d.path == path)
        .map(|d| (d.position_3d, d.height_u));
    let panel = source
        .panels
        .iter()
        .find(|p| p.id == path)
        .map(|p| (p.position_3d, p.height_u));
    let (position, height) = compute
        .or(switch)
        .or(panel)
        .unwrap_or_else(|| panic!("{path} is not an expanded device"));
    (position.unwrap().y, height.unwrap())
}
