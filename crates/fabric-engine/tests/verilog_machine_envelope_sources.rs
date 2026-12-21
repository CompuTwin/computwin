#![cfg(feature = "verilog")]
//! The NUMA client machines and the fill-in templates, verified by analysis (RT-ARCH-809).
//!
//! A machine-scope project is a host with no rack. Its structure follows from the authored
//! parameters: two sockets with four NUMA domains each (NPS4), one CPU group and one memory group
//! per domain, one NIC bound to the host's only fabric port, and no claim of OEM wiring, capacity,
//! core count or PCIe fact. The NUMA domains are also compared with the `numa` section of the
//! configured specification that authors them (an input). The source-envelope entrypoints wrap the
//! same logical machine in the datacenter, rack and tray scopes that the original authored; their
//! rack origins and top-down U slots are compared with the Tcl constraints that author them, the
//! rack height with the rack specification, and the wrapped machine is required to equal the plain
//! machine. Mutated models are rejected by the same check functions.
use crate::phys::PhysicalTestBuild;
use fabric_model::{schema::NodeKind, FabricDef, PortDirection};
use serde_json::{json, Value};
use std::collections::BTreeMap;

use crate::fabric_analysis::placement_violations;
use crate::machines_analysis::{
    assert_mutations_rejected, machine_violations, manifest_specs, numa_spec_violations,
    numa_violations, root, tcl_position_mm, tcl_rack_u,
};

const SOCKETS: usize = 2;
/// NPS4: four NUMA domains per socket; one cpu group and one memory group per domain.
const DOMAINS_PER_SOCKET: usize = 4;

struct Case {
    /// Design directory under examples/designs.
    project: &'static str,
    /// Computers of the plain project.
    owners: &'static [&'static str],
    /// Computers of the source-envelope project.
    envelope_owners: &'static [&'static str],
    /// Prefix of component ids (`hardware/` when the group cells sit under a `hardware` scope).
    component_prefix: &'static str,
    /// The machine has an internal NUMA topology (the GPU placeholder has none).
    numa: bool,
    /// Rack path of the envelope.
    rack: &'static str,
}

const NUMA: Case = Case {
    project: "numa",
    owners: &["host"],
    envelope_owners: &["Lab/A/machine/host"],
    component_prefix: "hardware/",
    numa: true,
    rack: "Lab/A",
};
const NUMA_INTERLEAVED: Case = Case {
    project: "numa-interleaved",
    owners: &["host"],
    envelope_owners: &["Lab/A/machine/host"],
    component_prefix: "hardware/",
    numa: true,
    rack: "Lab/A",
};
const CPU: Case = Case {
    project: "fill-in-cpu-node",
    owners: &["Lab/FillIn/machine/host"],
    envelope_owners: &["Lab/FillIn/machine/host"],
    component_prefix: "",
    numa: true,
    rack: "Lab/FillIn",
};
const GPU: Case = Case {
    project: "fill-in-gpu-node",
    owners: &[
        "Lab/FillIn/node0/accelerator",
        "Lab/FillIn/node1/accelerator",
    ],
    envelope_owners: &[
        "Lab/FillIn/node0/accelerator",
        "Lab/FillIn/node1/accelerator",
    ],
    component_prefix: "",
    numa: false,
    rack: "Lab/FillIn",
};

fn compile(project: &str, entry: &str) -> PhysicalTestBuild {
    let path = root().join("examples/designs").join(project).join(entry);
    crate::phys::build(&path).unwrap_or_else(|e| panic!("{project}/{entry} must compile: {e:#}"))
}

/// Machine-scope structure as formulas of the authored parameters.
fn structure_violations(case: &Case, f: &FabricDef, owners: &[&str]) -> Vec<String> {
    let mut bad = machine_violations(f);
    let got: Vec<&str> = f.computes.iter().map(|c| c.path.as_str()).collect();
    if got != owners {
        bad.push(format!("computers are {got:?}, expected {owners:?}"));
    }
    if f.computes
        .iter()
        .any(|c| c.ports[0].direction != PortDirection::Up)
    {
        bad.push("a machine nic faces the fabric, not up".into());
    }
    if !case.numa {
        if f.internal_topology
            .as_ref()
            .is_some_and(|i| !i.instances.is_empty())
        {
            bad.push("the placeholder invents an internal topology".into());
        }
        return bad;
    }
    bad.extend(numa_violations(f, SOCKETS, DOMAINS_PER_SOCKET));
    let domains = SOCKETS * DOMAINS_PER_SOCKET;
    let internal = f.internal_topology.as_ref().unwrap();
    if internal.instances.len() != owners.len() {
        bad.push("one instance per machine expected".into());
    }
    for i in &internal.instances {
        let count = |k| i.topology.components.iter().filter(|c| c.kind == k).count();
        use fabric_model::internal_topology::ComponentKind::*;
        if (count(Cpu), count(Memory), count(Nic)) != (domains, domains, 1) {
            bad.push(format!(
                "{} has the wrong component population",
                i.owner_path
            ));
        }
        if i.topology.components.len() != 2 * domains + 1 {
            bad.push(format!("{} has stray components", i.owner_path));
        }
    }
    bad
}

type Mutations = Vec<(&'static str, Box<dyn Fn(&mut FabricDef)>)>;

fn topology_mut(f: &mut FabricDef) -> &mut fabric_model::internal_topology::TopologyTemplate {
    // Mutable access detaches this instance's shared topology.
    &mut f.internal_topology.as_mut().unwrap().instances[0].topology
}

fn numa_mutations() -> Mutations {
    vec![
        (
            "cpu in two domains",
            Box::new(|f| {
                let numa = topology_mut(f).configured_numa.as_mut().unwrap();
                let c = numa.domains[0].cpu_components[0].clone();
                numa.domains[1].cpu_components.push(c);
            }),
        ),
        (
            "memory in no domain",
            Box::new(|f| {
                topology_mut(f).configured_numa.as_mut().unwrap().domains[0]
                    .memory_components
                    .clear()
            }),
        ),
        (
            "domain on an undeclared socket",
            Box::new(|f| {
                topology_mut(f).configured_numa.as_mut().unwrap().domains[0].socket_id =
                    "socket_z".into()
            }),
        ),
        (
            "unbalanced sockets",
            Box::new(|f| {
                let numa = topology_mut(f).configured_numa.as_mut().unwrap();
                let own = numa.domains[0].socket_id.clone();
                let other = numa.sockets.iter().find(|s| **s != own).unwrap().clone();
                numa.domains[0].socket_id = other;
            }),
        ),
        (
            "component removed",
            Box::new(|f| {
                topology_mut(f).components.pop();
            }),
        ),
        (
            "component kind changed",
            Box::new(|f| {
                topology_mut(f).components[0].kind =
                    fabric_model::internal_topology::ComponentKind::Memory
            }),
        ),
        (
            "binding to another port",
            Box::new(|f| {
                f.internal_topology.as_mut().unwrap().instances[0].bindings[0]
                    .endpoint
                    .port = Some("other".into())
            }),
        ),
        (
            "invented capacity",
            Box::new(|f| topology_mut(f).components[8].capacity_bytes = Some(1 << 30)),
        ),
        (
            "invented OEM link",
            Box::new(|f| {
                use fabric_model::internal_topology::{TopologyEndpoint, TopologyLink};
                let ep = |c: &str| TopologyEndpoint {
                    component: c.into(),
                    port: None,
                };
                let t = topology_mut(f);
                let (a, b) = (t.components[0].id.clone(), t.components[8].id.clone());
                t.links.push(TopologyLink {
                    id: "l".into(),
                    from: ep(&a),
                    to: ep(&b),
                    medium: "memory".into(),
                    bidirectional: true,
                    resources: vec![],
                })
            }),
        ),
    ]
}

fn machine_mutations() -> Mutations {
    vec![
        ("nic count", Box::new(|f| f.computes[0].num_nics = 2)),
        (
            "nic faces the fabric",
            Box::new(|f| f.computes[0].ports[0].direction = PortDirection::Down),
        ),
        (
            "port renamed",
            Box::new(|f| f.computes[0].ports[0].path = "other/nic0".into()),
        ),
        (
            "claimed gpu inventory",
            Box::new(|f| {
                let p = f.computes[0].path.clone();
                f.device_hardware_facts
                    .get_mut(&p)
                    .unwrap()
                    .configured_gpu_count = Some(8)
            }),
        ),
        (
            "claimed complete inventory",
            Box::new(|f| {
                let p = f.computes[0].path.clone();
                f.device_hardware_facts
                    .get_mut(&p)
                    .unwrap()
                    .inventory_complete = true
            }),
        ),
    ]
}

fn run_machine(case: &Case) {
    let design = compile(case.project, "design.v");
    let f = &design.fabric;
    let specs = manifest_specs(
        &root()
            .join("examples/designs")
            .join(case.project)
            .join("design.json"),
    );
    let check = |f: &FabricDef| {
        let mut bad = structure_violations(case, f, case.owners);
        if case.numa {
            bad.extend(numa_spec_violations(f, &specs, ""));
        }
        bad
    };
    let mut mutations = machine_mutations();
    if case.numa {
        mutations.extend(numa_mutations());
    }
    assert_mutations_rejected(case.project, f, &check, mutations);
    assert!(f.racks.is_empty() && f.device_rack_placements.is_empty());
    assert!(f
        .computes
        .iter()
        .all(|c| c.height_u.is_none() && c.position_3d.is_none()));
    assert!(f
        .graph_hierarchy
        .iter()
        .all(|n| n.kind == NodeKind::Compute));
    // The product's own materialization and validation.
    let view = fabric_engine::materialization::materialize_base_only(f).unwrap();
    assert!(view.racks.is_empty() && view.device_geometry.is_empty());
    assert!(view
        .devices
        .iter()
        .all(|d| d.height_u.is_none() && d.position.is_none() && d.rack_id.is_none()));
    assert!(fabric_trust::validate_materialized(f, &view).is_empty());
    // Source-free persistence keeps the model and still satisfies every check.
    let (_stored, decoded) = design.reopen().unwrap();
    design.assert_round_trip();
    assert!(check(&decoded.fabric).is_empty());
}

#[test]
fn numa_machine_follows_its_nps4_parameters_and_specification() {
    run_machine(&NUMA);
}
#[test]
fn numa_interleaved_machine_follows_its_parameters_and_specification() {
    run_machine(&NUMA_INTERLEAVED);
}
#[test]
fn fill_in_cpu_machine_follows_its_parameters_and_specification() {
    run_machine(&CPU);
}
#[test]
fn fill_in_gpu_machines_are_opaque_compute_boundaries() {
    run_machine(&GPU);
}

/// The contiguous layout places domain `k` on socket `k / DOMAINS_PER_SOCKET` with cpu and memory
/// group `k`; the interleaved sensitivity variant alternates the sockets (`k % SOCKETS`) and keeps
/// the same groups.
#[test]
fn contiguous_and_interleaved_layouts_follow_their_domain_formulas() {
    for (case, interleaved) in [(&NUMA, false), (&NUMA_INTERLEAVED, true), (&CPU, false)] {
        let design = compile(case.project, "design.v");
        let internal = design.fabric.internal_topology.as_ref().unwrap();
        let numa = internal.instances[0]
            .topology
            .configured_numa
            .as_ref()
            .unwrap();
        for (k, d) in numa.domains.iter().enumerate() {
            let socket = if interleaved {
                k % SOCKETS
            } else {
                k / DOMAINS_PER_SOCKET
            };
            let letter = (b'a' + k as u8) as char;
            assert_eq!(
                d.socket_id, numa.sockets[socket],
                "{} domain {k}",
                case.project
            );
            assert_eq!(
                d.cpu_components,
                [format!("{}cpu_{letter}", case.component_prefix)]
            );
            assert_eq!(
                d.memory_components,
                [format!("{}memory_{letter}", case.component_prefix)]
            );
        }
        assert_eq!(numa.domains.len(), SOCKETS * DOMAINS_PER_SOCKET);
    }
}

// ---------------------------------------------------------------------------
// Source-envelope entrypoints (RT-ARCH-127): the same machine inside the authored datacenter,
// rack and tray scopes, with rack origins and top-down U slots from the Tcl constraints.

/// Rack, placement and hierarchy invariants against the authored Tcl and specifications.
fn envelope_violations(
    f: &FabricDef,
    specs: &BTreeMap<String, Value>,
    tcl: &str,
    owners: &[&str],
    rack: &str,
) -> Vec<String> {
    let mut bad = placement_violations(f);
    let slots = tcl_rack_u(tcl);
    let origins = tcl_position_mm(tcl);
    if f.racks.iter().map(|r| r.id.as_str()).collect::<Vec<_>>()
        != origins.keys().collect::<Vec<_>>()
    {
        bad.push("racks differ from the Tcl rack origins".into());
    }
    if origins.keys().map(String::as_str).collect::<Vec<_>>() != [rack] {
        bad.push("Tcl origin is not the authored rack".into());
    }
    for r in &f.racks {
        match (origins.get(&r.id), &r.position_3d) {
            (Some(mm), Some(p)) if [p.x * 1000.0, p.y * 1000.0, p.z * 1000.0] == *mm => {}
            _ => bad.push(format!("rack {} is not at its authored origin", r.id)),
        }
    }
    let placed: Vec<&str> = f
        .device_rack_placements
        .keys()
        .map(String::as_str)
        .collect();
    let mut owners_sorted = owners.to_vec();
    owners_sorted.sort();
    if placed != owners_sorted
        || slots.keys().map(String::as_str).collect::<Vec<_>>() != owners_sorted
    {
        bad.push("placed devices differ from the machines and the Tcl slots".into());
    }
    for c in &f.computes {
        let facts = f.device_hardware_facts.get(&c.path);
        let height = facts
            .and_then(|h| specs.get(&h.specification_id))
            .and_then(crate::machines_analysis::spec_rack_units);
        if height.is_none() || c.height_u != height {
            bad.push(format!(
                "{} height {:?} differs from its specification {height:?}",
                c.path, c.height_u
            ));
        }
        match (f.device_rack_placements.get(&c.path), slots.get(&c.path)) {
            (Some(p), Some(u))
                if p.start_u == *u && Some(p.height_u) == height && p.rack_path == rack => {}
            other => bad.push(format!(
                "{} placement {other:?} differs from the Tcl slot",
                c.path
            )),
        }
    }
    for r in &f.racks {
        let units = specs
            .get(&r.rack_type)
            .and_then(crate::machines_analysis::spec_rack_units);
        let Some(units) = units else {
            bad.push(format!("rack {} has no specified height", r.id));
            continue;
        };
        for (d, p) in &f.device_rack_placements {
            if p.rack_path == r.id && p.start_u + p.height_u - 1 > units {
                bad.push(format!("{d} does not fit the {units}U rack"));
            }
        }
    }
    // Hierarchy: datacenter / rack / tray / machine, each node's parent and local id follow its path.
    let kinds = [
        NodeKind::Datacenter,
        NodeKind::Rack,
        NodeKind::Tray,
        NodeKind::Compute,
    ];
    for n in &f.graph_hierarchy {
        let (parent, local) = match n.path.rsplit_once('/') {
            Some((p, l)) => (Some(p), l),
            None => (None, n.path.as_str()),
        };
        if n.parent_path.as_deref() != parent || n.local_id != local {
            bad.push(format!(
                "hierarchy node {} is not consistent with its path",
                n.path
            ));
        }
    }
    for o in owners {
        let kind_of = |p: &str| {
            f.graph_hierarchy
                .iter()
                .find(|n| n.path == p)
                .map(|n| n.kind.clone())
        };
        let mut chain = vec![];
        let mut cur = Some(o.to_string());
        while let Some(p) = cur {
            chain.push(kind_of(&p));
            cur = p.rsplit_once('/').map(|(a, _)| a.to_owned());
        }
        chain.reverse();
        if chain != kinds.iter().cloned().map(Some).collect::<Vec<_>>() {
            bad.push(format!("{o} is not under datacenter/rack/tray: {chain:?}"));
        }
    }
    bad
}

fn envelope_mutations(two_devices: bool) -> Mutations {
    let mut m: Mutations = vec![
        (
            "rack moved",
            Box::new(|f| f.racks[0].position_3d.as_mut().unwrap().x = 0.6),
        ),
        ("rack renamed", Box::new(|f| f.racks[0].id = "Lab/B".into())),
        (
            "device height",
            Box::new(|f| f.computes[0].height_u = Some(2)),
        ),
        (
            "slot moved",
            Box::new(|f| {
                f.device_rack_placements
                    .values_mut()
                    .next()
                    .unwrap()
                    .start_u += 1
            }),
        ),
        (
            "slot beyond the rack",
            Box::new(|f| {
                f.device_rack_placements
                    .values_mut()
                    .next()
                    .unwrap()
                    .start_u = 5
            }),
        ),
        (
            "tray demoted",
            Box::new(|f| {
                f.graph_hierarchy
                    .iter_mut()
                    .find(|n| n.kind == NodeKind::Tray)
                    .unwrap()
                    .kind = NodeKind::Row
            }),
        ),
        (
            "unplaced device",
            Box::new(|f| {
                let k = f.device_rack_placements.keys().next().unwrap().clone();
                f.device_rack_placements.remove(&k);
            }),
        ),
    ];
    if two_devices {
        m.push((
            "overlapping slots",
            Box::new(|f| {
                let u = f.device_rack_placements.values().next().unwrap().start_u;
                f.device_rack_placements
                    .values_mut()
                    .last()
                    .unwrap()
                    .start_u = u;
            }),
        ));
    }
    m
}

fn run_envelope(case: &Case) {
    let dir = root().join("examples/designs").join(case.project);
    let design = compile(case.project, "source-envelope.json");
    let f = &design.fabric;
    let specs = manifest_specs(&dir.join("source-envelope.json"));
    let tcl = std::fs::read_to_string(dir.join("source-envelope.tcl")).unwrap();
    let check = |f: &FabricDef| {
        let mut bad = structure_violations(case, f, case.envelope_owners);
        bad.extend(envelope_violations(
            f,
            &specs,
            &tcl,
            case.envelope_owners,
            case.rack,
        ));
        if case.numa {
            bad.extend(numa_spec_violations(f, &specs, ""));
        }
        bad
    };
    let mut mutations = envelope_mutations(case.envelope_owners.len() > 1);
    mutations.extend(machine_mutations());
    if case.numa {
        mutations.extend(numa_mutations());
    }
    assert_mutations_rejected(case.project, f, &check, mutations);
    // The envelope wraps the very same logical machine: components, NUMA and bindings agree with
    // the plain project once owner paths are set aside.
    let plain = compile(case.project, "design.v");
    let shape = |d: &PhysicalTestBuild| -> Vec<Value> {
        d.fabric
            .internal_topology
            .iter()
            .flat_map(|i| &i.instances)
            .map(|i| {
                json!({
                    "components": i.topology.components.iter()
                        .map(|c| json!([c.id, c.kind, c.ports])).collect::<Vec<_>>(),
                    "numa": i.topology.configured_numa,
                    "binding": i.bindings.iter().map(|b| &b.endpoint).collect::<Vec<_>>(),
                })
            })
            .collect()
    };
    assert_eq!(shape(&design), shape(&plain));
    assert_eq!(design.fabric.computes.len(), plain.fabric.computes.len());
    let view = fabric_engine::materialization::materialize_base_only(f).unwrap();
    assert!(fabric_trust::validate_materialized(f, &view).is_empty());
    let (_stored, decoded) = design.reopen().unwrap();
    design.assert_round_trip();
    assert!(check(&decoded.fabric).is_empty());
}

#[test]
fn numa_source_envelope_follows_its_tcl_and_specifications() {
    run_envelope(&NUMA);
}
#[test]
fn numa_interleaved_source_envelope_follows_its_tcl_and_specifications() {
    run_envelope(&NUMA_INTERLEAVED);
}
#[test]
fn fill_in_cpu_source_envelope_follows_its_tcl_and_specifications() {
    run_envelope(&CPU);
}
#[test]
fn fill_in_gpu_source_envelope_follows_its_tcl_and_specifications() {
    run_envelope(&GPU);
}
