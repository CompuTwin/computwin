#![cfg(feature = "verilog")]
//! The source Dragonfly (`examples/designs/dragonfly-source` and its structural twin) is verified
//! by analysis, not by comparison with a saved expansion (RT-ARCH-809): the wiring is written as
//! formulas of the design parameters and checked against the built model, the product's graph
//! distances are compared with hop distances of an independent formula graph, and every check is
//! shown to reject deliberately wrong designs.
use fabric_model::{FabricDef, PortDirection};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::{fs, path::PathBuf};

include!("support/topology_analysis.rs");
use topo::{ends, sorted_pair};

mod rotating {
    include!("support/rotating_tier_formula.rs");
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The authored dimensions: groups, routers per group, parallel links per group pair, racks of
/// eight endpoints per group (the editable population).
#[derive(Clone, Copy)]
struct Spec {
    groups: usize,
    routers: usize,
    links: usize,
    racks: usize,
}

const SOURCE: Spec = Spec {
    groups: 4,
    routers: 4,
    links: 1,
    racks: 4,
};

impl Spec {
    fn endpoints_per_group(&self) -> usize {
        self.racks * 8
    }
    fn hosts(&self) -> usize {
        self.groups * self.endpoints_per_group()
    }
    fn local_links(&self) -> usize {
        self.groups * self.routers * (self.routers - 1) / 2
    }
    fn global_links(&self) -> usize {
        self.groups * (self.groups - 1) / 2 * self.links
    }
}

fn host(g: usize, e: usize) -> String {
    format!(
        "DC/HALL/groups[{g}]/group/racks[{}]/rack/nodes[{}]/node",
        e / 8,
        e % 8
    )
}
fn router(g: usize, r: usize) -> String {
    format!("DC/HALL/groups[{g}]/group/routers[{r}]/rack/group")
}

/// A formula link: two port paths and the cable length in mm.
type Link = (String, String, u64);

/// The expected wiring as formulas of the spec: endpoint `e` of a group attaches through the
/// rotating tier of `dragonfly_source.v` (`rt_rotating_tier_ports(SOURCES=endpoints,
/// DESTINATIONS=routers, LINKS_PER_SOURCE=1)`, the exact formula of `rotating_tier_formula.rs`) to
/// a router and its endpoint-bank port, offset by the `routers - 1 + globals` fabric ports; routers are fully
/// connected inside a group (router a port b-1 with router b port a, a < b); group pair (a, b)
/// link `l` uses router `((a + b) * links + l) % routers` on each side, consuming that router's
/// next free global slot.
fn expected(s: &Spec) -> Vec<Link> {
    let mut links = Vec::new();
    let global_slots = 1; // one global port per router in the source design
    for g in 0..s.groups {
        for e in 0..s.endpoints_per_group() {
            let (r, bank_port) = rotating::rotating_destination(e, 0, s.routers, 1);
            links.push((
                format!("{}/nic0", host(g, e)),
                format!(
                    "{}/p{}",
                    router(g, r),
                    s.routers - 1 + global_slots + bank_port
                ),
                2000,
            ));
        }
        for a in 0..s.routers {
            for b in a + 1..s.routers {
                links.push((
                    format!("{}/p{}", router(g, a), b - 1),
                    format!("{}/p{}", router(g, b), a),
                    2000,
                ));
            }
        }
    }
    let mut next = std::collections::BTreeMap::new();
    for a in 0..s.groups {
        for b in a + 1..s.groups {
            for l in 0..s.links {
                let r = ((a + b) * s.links + l) % s.routers;
                let mut take = |g| {
                    let slot = next.entry((g, r)).or_insert(s.routers - 1);
                    *slot += 1;
                    *slot - 1
                };
                let (pa, pb) = (take(a), take(b));
                links.push((
                    format!("{}/p{pa}", router(a, r)),
                    format!("{}/p{pb}", router(b, r)),
                    10000,
                ));
            }
        }
    }
    links
}

fn structure_violations(f: &FabricDef, s: &Spec) -> Vec<String> {
    let mut bad = topo::port_use_violations(f);
    bad.extend(topo::placement_violations(f));
    let mut note = |ok: bool, what: String| {
        if !ok {
            bad.push(what);
        }
    };
    note(
        f.computes.len() == s.hosts(),
        format!("hosts {}", f.computes.len()),
    );
    note(
        f.switches.len() == s.groups * s.routers,
        format!("routers {}", f.switches.len()),
    );
    note(
        f.connections.len() == s.hosts() + s.local_links() + s.global_links(),
        format!("connections {}", f.connections.len()),
    );
    note(
        f.switches
            .iter()
            .all(|d| d.ports.len() >= s.routers - 1 + 1 + 8),
        "router radix".into(),
    );
    note(
        f.computes.iter().all(|d| d.ports.len() == 1),
        "one NIC per endpoint".into(),
    );
    note(
        f.computes
            .iter()
            .flat_map(|d| &d.ports)
            .all(|p| p.direction == PortDirection::Up),
        "endpoint port roles".into(),
    );
    note(f.panels.is_empty(), "no panels".into());
    note(
        f.connections
            .iter()
            .all(|c| c.positions == 2 && c.medium == fabric_model::CableMedium::Fiber),
        "duplex fiber".into(),
    );
    let want: BTreeSet<(String, String, u64)> = expected(s)
        .into_iter()
        .map(|(a, b, l)| {
            let (a, b) = sorted_pair(a, b);
            (a, b, l)
        })
        .collect();
    let got: BTreeSet<(String, String, u64)> = f
        .connections
        .iter()
        .map(|c| {
            let (a, b) = ends(c);
            (a, b, c.length_nm.map_or(0, |l| l.nm() / 1_000_000))
        })
        .collect();
    note(
        got == want,
        format!(
            "wiring differs: {} vs {} links, first missing {:?}",
            got.len(),
            want.len(),
            want.difference(&got).next()
        ),
    );
    bad
}

/// Hop distances from the formula graph: hosts and routers as nodes.
fn distance_violations(f: &FabricDef, s: &Spec) -> Vec<String> {
    let mut hosts = Vec::new();
    let mut ports = Vec::new();
    for g in 0..s.groups {
        for e in 0..s.endpoints_per_group() {
            hosts.push(host(g, e));
            ports.push(format!("{}/nic0", host(g, e)));
        }
    }
    let edges: Vec<(String, String)> = expected(s)
        .into_iter()
        .map(|(a, b, _)| (topo::split(&a).0.to_owned(), topo::split(&b).0.to_owned()))
        .collect();
    topo::distance_violations(f, &ports, &topo::device_hops(&hosts, &edges))
}

fn analyses(f: &FabricDef, s: &Spec) -> Vec<String> {
    let mut bad = structure_violations(f, s);
    bad.extend(distance_violations(f, s));
    bad
}

/// Deliberately wrong designs: each must be flagged.
fn mutations_are_rejected(good: &FabricDef, s: &Spec) {
    let find = |f: &FabricDef, pred: &dyn Fn(&fabric_model::ConnectionDef) -> bool| {
        f.connections.iter().position(|c| pred(c)).unwrap()
    };
    let long =
        |c: &fabric_model::ConnectionDef| c.length_nm.map(|l| l.nm()) == Some(10_000_000_000);
    let nic = |c: &fabric_model::ConnectionDef| {
        c.src_path.ends_with("/nic0") || c.dst_path.ends_with("/nic0")
    };
    let local = |c: &fabric_model::ConnectionDef| !long(c) && !nic(c);
    for (name, index) in [
        ("endpoint", find(good, &nic)),
        ("local", find(good, &local)),
        ("global", find(good, &long)),
    ] {
        let mut broken = good.clone();
        broken.connections.remove(index);
        assert!(
            !structure_violations(&broken, s).is_empty(),
            "removed {name} link must reject"
        );
    }
    // Losing a router's global link isolates no host, so the graph analysis is shown on its own:
    // dropping every link of group 3's routers to other groups changes distances.
    let mut cut = good.clone();
    cut.connections.retain(|c| {
        !(long(c) && (c.src_path.contains("groups[3]") || c.dst_path.contains("groups[3]")))
    });
    assert!(
        !distance_violations(&cut, s).is_empty(),
        "isolated group must reject"
    );
    // A miswired pair: two global links trade a router port across groups.
    let globals: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| long(c))
        .map(|(i, _)| i)
        .collect();
    let (a, b) = (globals[0], globals[globals.len() - 1]);
    let mut swapped = good.clone();
    let (da, db) = (
        swapped.connections[a].dst_path.clone(),
        swapped.connections[b].dst_path.clone(),
    );
    assert_ne!(da, db);
    swapped.connections[a].dst_path = db;
    swapped.connections[b].dst_path = da;
    assert!(
        !structure_violations(&swapped, s).is_empty(),
        "swapped global endpoints must reject"
    );
    // Two endpoints on one router trade endpoint-bank ports: the router-level wiring is unchanged
    // but the rotating-tier port assignment is wrong.
    let endpoints: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| nic(c))
        .map(|(i, _)| i)
        .collect();
    let router_end = |f: &FabricDef, i: usize| {
        let c = &f.connections[i];
        if c.src_path.ends_with("/nic0") {
            c.dst_path.clone()
        } else {
            c.src_path.clone()
        }
    };
    let first = router_end(good, endpoints[0]);
    let same_router = endpoints[1..]
        .iter()
        .copied()
        .find(|&i| {
            let other = router_end(good, i);
            other != first && other.rsplit_once('/').unwrap().0 == first.rsplit_once('/').unwrap().0
        })
        .expect("two endpoints on one router");
    let mut traded = good.clone();
    for (i, port) in [
        (endpoints[0], router_end(good, same_router)),
        (same_router, first.clone()),
    ] {
        let c = &mut traded.connections[i];
        if c.src_path.ends_with("/nic0") {
            c.dst_path = port;
        } else {
            c.src_path = port;
        }
    }
    assert!(
        !structure_violations(&traded, s).is_empty(),
        "endpoints trading ports on one router must reject"
    );
    // Wrong arity: the design against a spec with two links per group pair, and a different
    // endpoint population.
    assert!(
        !structure_violations(good, &Spec { links: 2, ..*s }).is_empty(),
        "wrong arity must reject"
    );
    assert!(
        !structure_violations(good, &Spec { groups: 5, ..*s }).is_empty(),
        "wrong group count must reject"
    );
    let mut role = good.clone();
    role.computes[0].ports[0].direction = PortDirection::Fabric;
    assert!(
        !structure_violations(&role, s).is_empty(),
        "role mutation must reject"
    );
    let mut length = good.clone();
    let i = find(good, &long);
    length.connections[i].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
    assert!(
        !structure_violations(&length, s).is_empty(),
        "length mutation must reject"
    );
}

#[test]
fn native_dragonfly_sources_satisfy_their_parameter_derived_structure() {
    for suffix in ["intent", "structure"] {
        let fixture = copied_variant(4, suffix);
        let compiled = crate::phys::build(&fixture.path().join("design.v"))
            .unwrap_or_else(|e| panic!("native source-equivalent Dragonfly must compile: {e:#}"));
        assert!(
            compiled
                .components
                .values()
                .flat_map(|c| c.modes.values())
                .all(|m| m.lanes.is_none()),
            "source hardware and cables must retain unknown electrical lane counts"
        );
        let fabric = &compiled.fabric;
        assert_group_ownership(fabric, suffix == "structure");
        let view = fabric_engine::materialization::materialize(fabric, Default::default()).unwrap();
        assert_eq!(analyses(fabric, &SOURCE), Vec::<String>::new());
        assert!(fabric.device_geometry.is_empty());
        assert!(fabric
            .computes
            .iter()
            .all(|d| d.part.is_none() && d.position_3d.is_none()));
        assert!(fabric
            .switches
            .iter()
            .all(|d| d.part.is_none() && d.position_3d.is_none()));
        assert!(fabric_trust::validate_materialized(fabric, &view).is_empty());
        mutations_are_rejected(fabric, &SOURCE);
        drop(fixture);
        let (_stored, decoded) = compiled.reopen().unwrap();
        assert_group_ownership(&decoded.fabric, suffix == "structure");
        compiled.assert_round_trip();
    }
}

fn copied(racks_per_group: u32) -> tempfile::TempDir {
    copied_variant(racks_per_group, "intent")
}
fn copied_variant(racks_per_group: u32, suffix: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let project = match suffix {
        "intent" => "dragonfly-source",
        "structure" => "dragonfly-source-structure",
        _ => panic!("unknown original {suffix}"),
    };
    let original = root().join(format!("examples/designs/{project}"));
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    for key in ["sources", "specifications", "constraints"] {
        for input in manifest[key].as_array_mut().unwrap() {
            let file = original
                .join(input.as_str().unwrap())
                .canonicalize()
                .unwrap();
            let name = file.file_name().unwrap();
            assert!(!tmp.path().join(name).exists());
            fs::copy(&file, tmp.path().join(name)).unwrap();
            *input = json!(name.to_str().unwrap());
        }
    }
    fs::create_dir(tmp.path().join("lib")).unwrap();
    for (file, name) in [
        ("libraries/devices/dragonfly_source.v", "devices.v"),
        (
            "libraries/topologies/dragonfly_source.v",
            "source_topology.v",
        ),
        (
            "libraries/topologies/dragonfly_ports.v",
            "dragonfly_ports.v",
        ),
        ("libraries/topologies/rotating_tier.v", "rotating_tier.v"),
    ] {
        fs::copy(root().join(file), tmp.path().join("lib").join(name)).unwrap();
    }
    manifest["library_dirs"] = json!(["lib"]);
    manifest["parameters"]["RACKS_PER_GROUP"] = json!(racks_per_group);
    fs::write(
        tmp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    tmp
}

#[test]
fn editable_dragonfly_populations_satisfy_their_parameter_derived_structure() {
    for racks in [1, 2, 3] {
        let fixture = copied(racks);
        let compiled = crate::phys::build(&fixture.path().join("design.v")).unwrap();
        let spec = Spec {
            racks: racks as usize,
            ..SOURCE
        };
        assert_group_ownership(&compiled.fabric, false);
        assert_eq!(
            analyses(&compiled.fabric, &spec),
            Vec::<String>::new(),
            "{racks} racks per group"
        );
        // The same design is wrong for any other population.
        assert!(!structure_violations(
            &compiled.fabric,
            &Spec {
                racks: racks as usize + 1,
                ..SOURCE
            }
        )
        .is_empty());
        let view =
            fabric_engine::materialization::materialize(&compiled.fabric, Default::default())
                .unwrap();
        assert!(fabric_trust::validate_materialized(&compiled.fabric, &view).is_empty());
        drop(fixture);
        compiled.assert_round_trip();
    }
}

#[test]
fn dragonfly_population_outside_authored_hardware_is_rejected() {
    for racks in [0, 5] {
        let fixture = copied(racks);
        let result = crate::phys::build(&fixture.path().join("design.v"));
        let error = format!(
            "{:#}",
            result.expect_err("invalid source Dragonfly population must reject")
        );
        assert!(
            error.contains("rt_error_source_dragonfly_rack_population"),
            "{error}"
        );
    }
}

// The two pinned originals agree on hardware and wiring but explicitly disagree
// on placement ownership. Assert both facts independently of the path mapping.
fn assert_group_ownership(fabric: &fabric_model::FabricDef, physical: bool) {
    use fabric_model::{
        schema::NodeKind,
        topology_scope::{
            physical_row_owner, topology_scope_owner, validate_topology_scopes, TopologyScopeRole,
        },
        GraphHierarchyIndex,
    };
    let index = GraphHierarchyIndex::build(&fabric.graph_hierarchy).unwrap();
    validate_topology_scopes(&index, &fabric.topology_scopes).unwrap();
    assert_eq!(fabric.topology_scopes.len(), if physical { 0 } else { 4 });
    assert!(fabric
        .topology_scopes
        .values()
        .all(|role| *role == TopologyScopeRole::DragonflyGroup));
    assert_eq!(
        fabric
            .graph_hierarchy
            .iter()
            .filter(|node| node.kind == NodeKind::Row)
            .count(),
        if physical { 4 } else { 0 }
    );
    for rack in &fabric.racks {
        let row = physical_row_owner(&index, &fabric.topology_scopes, &rack.id).unwrap();
        let logical = topology_scope_owner(
            &index,
            &fabric.topology_scopes,
            &rack.id,
            TopologyScopeRole::DragonflyGroup,
        )
        .unwrap();
        if physical {
            let owner = row.expect("structure original declares a physical Row owner");
            assert_eq!(rack.row.as_deref(), Some(owner.path.as_str()));
            assert!(logical.is_none());
        } else {
            assert!(rack.row.is_none());
            assert!(row.is_none());
            let owner = logical.expect("intent original declares a DragonflyGroup owner");
            assert_eq!(owner.kind, NodeKind::TopologyScope);
            let mut missing = fabric.topology_scopes.clone();
            missing.remove(&owner.path);
            assert!(validate_topology_scopes(&index, &missing).is_err());
        }
    }
}

#[test]
fn dragonfly_source_free_variants_reject_exchanged_group_identity_and_row_ownership() {
    use fabric_model::{
        schema::NodeKind,
        topology_scope::{physical_row_owner, validate_topology_scopes, TopologyScopeRole},
        GraphHierarchyIndex,
    };
    for suffix in ["intent", "structure"] {
        let fixture = copied_variant(1, suffix);
        let pristine = crate::phys::build(&fixture.path().join("design.v")).unwrap();
        let groups: Vec<_> = pristine
            .fabric
            .graph_hierarchy
            .iter()
            .filter(|n| matches!(n.kind, NodeKind::Row | NodeKind::TopologyScope))
            .map(|n| n.path.clone())
            .collect();
        assert_eq!(groups.len(), 4);
        for exchange_kind in [false, true] {
            let mut forged = pristine.fabric.clone();
            if exchange_kind {
                let group = forged
                    .graph_hierarchy
                    .iter_mut()
                    .find(|n| n.path == groups[0])
                    .unwrap();
                group.kind = if suffix == "intent" {
                    NodeKind::Row
                } else {
                    NodeKind::TopologyScope
                };
                if suffix == "intent" {
                    forged.topology_scopes.remove(&groups[0]);
                } else {
                    forged
                        .topology_scopes
                        .insert(groups[0].clone(), TopologyScopeRole::DragonflyGroup);
                }
            } else {
                forged.racks[0].row = Some(
                    groups
                        .iter()
                        .find(|group| {
                            Some(group.as_str()) != pristine.fabric.racks[0].row.as_deref()
                        })
                        .unwrap()
                        .clone(),
                );
            }
            let index = GraphHierarchyIndex::build(&forged.graph_hierarchy).unwrap();
            let scopes_ok = validate_topology_scopes(&index, &forged.topology_scopes).is_ok();
            let rows_ok = forged.racks.iter().all(|rack| {
                physical_row_owner(&index, &forged.topology_scopes, &rack.id)
                    .map(|owner| owner.map(|n| n.path.as_str()) == rack.row.as_deref())
                    .unwrap_or(false)
            });
            assert!(
                !(scopes_ok && rows_ok),
                "{suffix} exchange_kind={exchange_kind} was not rejected"
            );
            let copy = pristine.clone_archive();
            {
                let db = rusqlite::Connection::open(
                    copy.path().join(fabric_engine::model_store::MODEL_FILE),
                )
                .unwrap();
                let changed = if exchange_kind {
                    let (from, to) = if suffix == "intent" {
                        ("\"topology_scope\"", "\"row\"")
                    } else {
                        ("\"row\"", "\"topology_scope\"")
                    };
                    db.execute(
                        "UPDATE physical_fact SET value = replace(value, ?1, ?2) WHERE collection = 'graph_hierarchy' AND value LIKE '%' || ?1 || '%'",
                        rusqlite::params![from, to],
                    )
                    .unwrap()
                } else {
                    db.execute(
                        "UPDATE physical_fact SET value = json_set(value, '$.row', ?1) WHERE collection = 'racks'",
                        rusqlite::params![forged.racks[0].row.as_deref().unwrap()],
                    )
                    .unwrap()
                };
                assert!(changed > 0);
            }
            assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
            let mut resealed = crate::phys::reseal(copy.path());
            let rebuild_dir = tempfile::tempdir().unwrap();
            assert!(fabric_engine::model_store::physical::rebuild_matching(
                &fixture.path().join("design.v"),
                rebuild_dir.path(),
                Default::default(),
                &resealed,
            )
            .is_err());
            resealed.model_id.clear();
        }
    }
}
