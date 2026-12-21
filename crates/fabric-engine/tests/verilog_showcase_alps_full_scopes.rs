#![cfg(feature = "verilog")]
//! The full Alps hierarchy and authored scope roles follow the grouped-dragonfly formulas
//! (RT-ARCH-809): the hierarchy is the datacenter and hall, then per group a `DragonflyGroup`
//! scope holding its compute racks (a panel and up to eight computers each) and one rack per
//! router (the router and its endpoint panel). The expected nodes, kinds, parents and roles are
//! written as formulas of the group count, the computer count, the computers per rack and the
//! routers per group; wrong hierarchies must be rejected.
use std::{collections::BTreeMap, path::PathBuf};

const GROUPS: usize = 24;
const COMPUTERS: usize = 2688;
const PER_RACK: usize = 8;
const ROUTERS: usize = 32;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// path -> (kind, parent, role) for the whole expected hierarchy.
fn expected() -> BTreeMap<String, (String, Option<String>, Option<String>)> {
    let mut nodes = BTreeMap::new();
    let mut add = |path: String, kind: &str, parent: Option<&str>, role: Option<&str>| {
        nodes.insert(
            path,
            (
                kind.to_owned(),
                parent.map(str::to_owned),
                role.map(str::to_owned),
            ),
        );
    };
    add("DC".into(), "Datacenter", None, None);
    add("DC/HALL".into(), "Hall", Some("DC"), None);
    for g in 0..GROUPS {
        let group = format!("DC/HALL/groups[{g}]/group");
        add(
            group.clone(),
            "TopologyScope",
            Some("DC/HALL"),
            Some("DragonflyGroup"),
        );
        let nodes_in_group = COMPUTERS / GROUPS + usize::from(g < COMPUTERS % GROUPS);
        for r in 0..nodes_in_group.div_ceil(PER_RACK) {
            let rack = format!("{group}/racks[{r}]/rack");
            add(rack.clone(), "Rack", Some(&group), None);
            add(format!("{rack}/panel"), "PatchPanel", Some(&rack), None);
            for n in 0..PER_RACK.min(nodes_in_group - r * PER_RACK) {
                add(
                    format!("{rack}/nodes[{n}]/node"),
                    "Compute",
                    Some(&rack),
                    None,
                );
            }
        }
        for s in 0..ROUTERS {
            let rack = format!("{group}/switches[{s}]/rack");
            add(rack.clone(), "Rack", Some(&group), None);
            add(format!("{rack}/panel"), "PatchPanel", Some(&rack), None);
            add(format!("{rack}/group"), "Switch", Some(&rack), None);
        }
    }
    nodes
}

fn actual(
    fabric: &fabric_model::FabricDef,
) -> BTreeMap<String, (String, Option<String>, Option<String>)> {
    fabric
        .graph_hierarchy
        .iter()
        .map(|n| {
            (
                n.path.clone(),
                (
                    format!("{:?}", n.kind),
                    n.parent_path.clone(),
                    fabric
                        .topology_scopes
                        .get(&n.path)
                        .map(|role| format!("{role:?}")),
                ),
            )
        })
        .collect()
}

/// The paths where a hierarchy differs from the formulas (missing, extra or different).
fn differences(fabric: &fabric_model::FabricDef) -> Vec<String> {
    let (want, got) = (expected(), actual(fabric));
    let mut bad: Vec<String> = want
        .iter()
        .filter(|(path, node)| got.get(*path) != Some(node))
        .map(|(path, node)| format!("{path}: want {node:?}, got {:?}", got.get(path)))
        .collect();
    bad.extend(
        got.keys()
            .filter(|p| !want.contains_key(*p))
            .map(|p| format!("{p}: unexpected")),
    );
    bad
}

#[test]
fn alps_full_hierarchy_and_roles_follow_the_group_formulas() {
    use fabric_engine::model_store::physical;
    let archive = tempfile::tempdir().unwrap();
    physical::build_archive(
        &root().join("examples/designs/showcase-alps/design.v"),
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let fabric = physical::load_primary(&db).unwrap().fabric().unwrap();
    let f = &fabric;
    let bad = differences(f);
    assert!(
        bad.is_empty(),
        "{} differences, first: {:#?}",
        bad.len(),
        &bad[..bad.len().min(5)]
    );
    // Counts that follow from the formulas: 24 group scopes, 336 compute racks, 768 router racks.
    assert_eq!(
        f.graph_hierarchy.len(),
        2 + GROUPS * (1 + ROUTERS * 3) + 336 * 2 + COMPUTERS
    );
    assert_eq!(f.topology_scopes.len(), GROUPS);

    // Wrong hierarchies must be rejected: a missing node, a wrong role, a wrong parent, a wrong
    // kind and an extra node.
    let mut missing = f.clone();
    missing
        .graph_hierarchy
        .retain(|n| !n.path.ends_with("groups[3]/group/racks[2]/rack/panel"));
    assert!(
        !differences(&missing).is_empty(),
        "missing node must reject"
    );
    let mut role = f.clone();
    let scope = role.topology_scopes.keys().next().unwrap().clone();
    role.topology_scopes.remove(&scope);
    assert!(!differences(&role).is_empty(), "missing role must reject");
    let mut parent = f.clone();
    let node = parent
        .graph_hierarchy
        .iter_mut()
        .find(|n| n.path.ends_with("switches[7]/rack"))
        .unwrap();
    node.parent_path = Some("DC/HALL".into());
    assert!(!differences(&parent).is_empty(), "wrong parent must reject");
    let mut kind = f.clone();
    let node = kind
        .graph_hierarchy
        .iter_mut()
        .find(|n| n.path.ends_with("switches[7]/rack/group"))
        .unwrap();
    node.kind = fabric_model::schema::NodeKind::Compute;
    assert!(!differences(&kind).is_empty(), "wrong kind must reject");
    let mut extra = f.clone();
    let mut copy = extra.graph_hierarchy[5].clone();
    copy.path.push_str("/extra");
    extra.graph_hierarchy.push(copy);
    assert!(!differences(&extra).is_empty(), "extra node must reject");
}
