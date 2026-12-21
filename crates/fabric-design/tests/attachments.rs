use fabric_design::{
    attachments::{Attachments, PortBit},
    identity::{HierarchyPath, PathSegment},
    root::{StructuralRoot, ROOT_FORMAT},
};
use serde_json::{json, Value};
fn path(parts: &[&str]) -> HierarchyPath {
    HierarchyPath(
        parts
            .iter()
            .map(|name| PathSegment::Instance {
                name: (*name).into(),
            })
            .collect(),
    )
}
fn port(parts: &[&str], ordinal: usize) -> PortBit {
    PortBit {
        instance: path(parts),
        port: "p".into(),
        ordinal,
    }
}
fn fixture() -> StructuralRoot {
    let mut instances = vec![];
    for (name, line) in [("left", 10), ("right", 11)] {
        instances.push(json!({"path":path(&[name]),"parent":path(&[]),"local_name":name,"module_type":"wrapper","original_module":"wrapper","specification":null,"source":format!("design.v:{line}")}));
        for (child, line) in [("reverse", 2), ("straight", 3)] {
            instances.push(json!({"path":path(&[name,child]),"parent":path(&[name]),"local_name":child,"module_type":"endpoint","original_module":"endpoint","specification":"endpoint.v1","source":format!("wrapper.v:{line}")}));
        }
    }
    instances.push(json!({"path":path(&["unused"]),"parent":path(&[]),"local_name":"unused","module_type":"endpoint","original_module":"endpoint","specification":"endpoint.v1","source":"design.v:12"}));
    let value = json!({"format":ROOT_FORMAT,"design":{
        "top":"design",
        "modules":{
            "design":{"cells":{
                "left":{"type":"wrapper","attributes":{"src":"design.v:10"},"connections":{"p":[101,102]}},
                "right":{"type":"wrapper","attributes":{"src":"design.v:11"},"connections":{"p":[201,202]}},
                "unused":{"type":"endpoint","attributes":{"src":"design.v:12"},"connections":{"p":[]}}
            }},
            "wrapper":{"ports":{"p":{"direction":"inout","bits":[1,2],"offset":4,"upto":1}},"netnames":{"alias":{"bits":[1,2]}},"cells":{
                "reverse":{"type":"endpoint","attributes":{"src":"wrapper.v:2"},"connections":{"p":[2,1]}},
                "straight":{"type":"endpoint","attributes":{"src":"wrapper.v:3"},"connections":{"p":[1,2]}}
            }},
            "endpoint":{"attributes":{"rt_spec":"endpoint.v1"},"ports":{"p":{"direction":"inout","bits":[7,12],"offset":10}}}
        },
        "declarations":{
            "design":{"name":"design","blackbox":false,"source":"design.v:1","parameters":[],"cells":[
                {"name":"left","source":"design.v:10","scopes":[]},{"name":"right","source":"design.v:11","scopes":[]},{"name":"unused","source":"design.v:12","scopes":[]}]},
            "wrapper":{"name":"wrapper","blackbox":false,"source":"wrapper.v:1","parameters":[],"cells":[
                {"name":"reverse","source":"wrapper.v:2","scopes":[]},{"name":"straight","source":"wrapper.v:3","scopes":[]}]},
            "endpoint":{"name":"endpoint","blackbox":true,"source":"endpoint.v:1","parameters":[],"cells":[]}
        },
        "instances":instances,
        "evidence":{"profile":"attachment.fixture.v1","tool_version":"captured test IR","inputs":[],"parameters":{}}
    }});
    StructuralRoot::decode(&serde_json::to_vec(&value).unwrap()).unwrap()
}
#[test]
fn exact_nested_permutation_isolated_scopes_and_optional_ports() {
    let root = fixture();
    let index = Attachments::from_root(&root).unwrap();
    for side in ["left", "right"] {
        for i in 0..2 {
            assert!(index
                .connected(
                    &port(&[side, "reverse"], i),
                    &port(&[side, "straight"], 1 - i)
                )
                .unwrap());
            assert!(!index
                .connected(&port(&[side, "reverse"], i), &port(&[side, "straight"], i))
                .unwrap());
            assert!(index
                .connected(&port(&[side, "straight"], i), &port(&[side], i))
                .unwrap());
            assert!(!index
                .connected(&port(&[side, "straight"], i), &port(&["unused"], i))
                .unwrap());
        }
    }
    assert!(!index
        .connected(
            &port(&["left", "straight"], 0),
            &port(&["right", "straight"], 0)
        )
        .unwrap());
    assert!(!index
        .connected(&port(&["unused"], 0), &port(&["unused"], 1))
        .unwrap());
    let mut shuffled = root.clone();
    shuffled.design.instances.reverse();
    let reordered = Attachments::from_root(&shuffled).unwrap();
    assert!(reordered
        .connected(
            &port(&["left", "reverse"], 0),
            &port(&["left", "straight"], 1)
        )
        .unwrap());
}
#[test]
fn coherent_binding_change_changes_relation_and_foreign_queries_reject() {
    let root = fixture();
    let mut changed = serde_json::to_value(&root).unwrap();
    changed["design"]["modules"]["wrapper"]["cells"]["reverse"]["connections"]["p"] = json!([1, 2]);
    let changed = StructuralRoot::decode(&serde_json::to_vec(&changed).unwrap()).unwrap();
    let index = Attachments::from_root(&changed).unwrap();
    assert!(index
        .connected(
            &port(&["left", "reverse"], 0),
            &port(&["left", "straight"], 0)
        )
        .unwrap());
    assert!(!index
        .connected(
            &port(&["left", "reverse"], 0),
            &port(&["left", "straight"], 1)
        )
        .unwrap());
    for query in [
        port(&["foreign"], 0),
        port(&["unused"], 2),
        PortBit {
            port: "foreign".into(),
            ..port(&["unused"], 0)
        },
    ] {
        assert!(index.connected(&query, &port(&["unused"], 0)).is_err());
    }
    let mut constant: Value = serde_json::to_value(&root).unwrap();
    constant["design"]["modules"]["design"]["cells"]["left"]["connections"]["p"] =
        json!(["0", 102]);
    let root = StructuralRoot::decode(&serde_json::to_vec(&constant).unwrap()).unwrap();
    assert!(Attachments::from_root(&root)
        .unwrap_err()
        .to_string()
        .contains("constant physical attachment"));
}
