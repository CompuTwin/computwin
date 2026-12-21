use fabric_verilog::specification::SpecificationRegistry;
use serde_json::{json, Value};

fn document() -> Value {
    json!({"format":"computwin.specifications.v1","components":[{
        "id":"configured.physical.owner.v1","revision":"1","kind":"datacenter",
        "source":{"title":"Configured route fixture","reference":"fixture","revision":"1"},
        "physical_context":{
            "facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]},"height_m":4}],
                "imports":[{"id":"drawing","type":"dxf","path":"not-loaded.dxf","source":"authored provenance only"}],
                "obstacles":[{"id":"column","room":"room","kind":"column","shape":{"type":"circle","center":[5,5],"radius_m":0.2},"keepout_m":0.3,"blocks_pathways":true}]},
            "pathways":[{"id":"tray","name":"Configured tray","room":"room","segments":[{"id":"segment","from":"a","to":"b","polyline":[[1,2,1],[3,2,1]]}]}],
            "route_policies":[{"id":"policy","objective":"shortest_valid","avoid_obstacles":true,"avoid_blocked_segments":true,"preferred_pathways":["tray"]}]
        }
    }]})
}

#[test]
fn typed_physical_context_is_exact_portable_provenance_not_a_cad_import() {
    let valid = document();
    let mut control = valid.clone();
    control["components"][0]
        .as_object_mut()
        .unwrap()
        .remove("physical_context");
    SpecificationRegistry::from_json(&control.to_string()).unwrap();
    SpecificationRegistry::from_json(&valid.to_string()).unwrap();
    for (pointer, replacement) in [
        ("/components/0/kind", json!("computer")),
        (
            "/components/0/physical_context/facility/units",
            json!("feet"),
        ),
        (
            "/components/0/physical_context/facility/rooms/0/bounds/max",
            json!([-1, 4, 10]),
        ),
        (
            "/components/0/physical_context/facility/obstacles/0/room",
            json!("missing"),
        ),
        (
            "/components/0/physical_context/facility/obstacles/0/shape/radius_m",
            json!(-1),
        ),
        (
            "/components/0/physical_context/pathways/0/segments/0/polyline",
            json!([[1, 2, 1]]),
        ),
        (
            "/components/0/physical_context/route_policies/0/preferred_pathways",
            json!(["missing"]),
        ),
    ] {
        let mut changed = valid.clone();
        *changed.pointer_mut(pointer).unwrap() = replacement;
        assert!(
            SpecificationRegistry::from_json(&changed.to_string()).is_err(),
            "accepted invalid physical context at {pointer}"
        );
    }
    let mut unknown = valid;
    unknown["components"][0]["physical_context"]["facility"]["rooms"][0]["invented_rating"] =
        json!(42);
    assert!(SpecificationRegistry::from_json(&unknown.to_string()).is_err());
}

#[test]
fn native_polygon_requires_simple_geometry_and_explicit_bounded_assessment() {
    let mut value = document();
    value["components"][0]["physical_context"]["facility"]["obstacles"][0]["shape"] =
        json!({"type":"polygon","points":[[0,0],[5,4],[0,3],[4,0]]});
    assert!(
        SpecificationRegistry::from_json(&value.to_string()).is_err(),
        "self-crossing polygon with nonzero signed area must be rejected"
    );
    for count in [256, 257] {
        let points = (0..count)
            .map(|i| {
                let angle = std::f64::consts::TAU * (i as f64) / (count as f64);
                [5.0 + angle.cos(), 5.0 + angle.sin()]
            })
            .collect::<Vec<_>>();
        value["components"][0]["physical_context"]["facility"]["obstacles"][0]["shape"] =
            json!({"type":"polygon","points":points});
        let result = SpecificationRegistry::from_json(&value.to_string());
        if count == 256 {
            result.unwrap();
        } else {
            let error = result.unwrap_err().to_string();
            assert!(error.contains("resource limit"), "{error}");
        }
    }
}

/// RT-ARCH-764: a key that belongs to the obstacle (keepout_m) or to another
/// unit (radius_cm), written inside the tagged shape, must be rejected
/// instead of silently dropped with the keepout lost.
#[test]
fn obstacle_shapes_reject_keys_of_other_variants() {
    let shape = "/components/0/physical_context/facility/obstacles/0/shape";
    let mut moved = document();
    let obstacle = moved
        .pointer_mut("/components/0/physical_context/facility/obstacles/0")
        .unwrap()
        .as_object_mut()
        .unwrap();
    let keepout = obstacle.remove("keepout_m").unwrap();
    obstacle["shape"]
        .as_object_mut()
        .unwrap()
        .insert("keepout_m".into(), keepout);
    let mut radius = document();
    radius
        .pointer_mut(shape)
        .unwrap()
        .as_object_mut()
        .unwrap()
        .insert("radius_cm".into(), json!(5));
    for (what, changed) in [("keepout_m", moved), ("radius_cm", radius)] {
        assert!(
            SpecificationRegistry::from_json(&changed.to_string()).is_err(),
            "accepted {what} inside the circle shape"
        );
    }
}
