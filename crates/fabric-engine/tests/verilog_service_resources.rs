#![cfg(feature = "verilog")]
mod term_track {
    use fabric_engine::build::{term_lower, BuildCx};
    use fabric_verilog::{elaborate::Elaborator, project::Project};
    use std::{collections::BTreeMap, path::Path, time::Duration};

    pub fn with_cx<T>(
        design: &Path,
        f: impl FnOnce(&BuildCx<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let project = Project::load(design).map_err(|e| format!("load: {e:#}"))?;
        let (registry, _) = fabric_engine::verilog::read_specifications(&project)
            .map_err(|e| format!("specifications: {e:#}"))?;
        let mut elaborator = Elaborator::default();
        elaborator.limits.timeout = Duration::from_secs(900);
        elaborator.limits.max_expansion = 10_000_000;
        let blocks = elaborator
            .elaborate_blocks(&project, &BTreeMap::new())
            .map_err(|e| format!("elaborate_blocks: {e:#}"))?;
        let cx = BuildCx::new(&blocks, &registry).map_err(|e| format!("{e:#}"))?;
        f(&cx)
    }

    pub fn term_error(design: &Path) -> Option<String> {
        with_cx(design, |cx| {
            term_lower(cx).map(|_| ()).map_err(|e| format!("{e:#}"))
        })
        .err()
    }
}

use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};
fn component(id: &str, kind: &str, ports: &[&str]) -> Value {
    let mut interfaces = serde_json::Map::new();
    for name in ports {
        interfaces.insert((*name).into(), json!({"direction":"inout", "granularity":"link", "binding":{"kind":"fixed", "terminals":[name]}, "required":false}));
    }
    json!({"id":id,"revision":"1","kind":kind,
        "source":{"title":"Configured service regression", "reference":"fixture", "revision":"1"},
        "interfaces":interfaces,
        "terminals":ports.iter().map(|id| json!({"id":id,"modes":[]})).collect::<Vec<_>>()})
}
fn project(path: &Path) {
    fs::write(
        path.join("design.v"),
        r#"
(* blackbox, rt_spec="fixture.cpu" *) module cpu(inout wire memory); endmodule
(* blackbox, rt_spec="fixture.memory" *) module memory(inout wire dram); endmodule
(* blackbox, rt_spec="fixture.service" *) module service(inout wire a,b); endmodule
(* rt_spec="fixture.host" *) module host;
 wire a,b;
 cpu cpu(.memory(a)); memory memory(.dram(b));
 service link(.a(a),.b(b));
endmodule
module design; host host(); endmodule
"#,
    )
    .unwrap();
    let mut host = component("fixture.host", "computer", &[]);
    host["service_resources"] = json!([
        {"id":"memory_service","capacity":{"value":{"literal":800000000},"unit":"bytes_per_second"}},
        {"id":"nic_service","capacity":{"value":{"unknown":"deliberately unspecified despite PCIe labels"},"unit":"bytes_per_second"}}
    ]);
    let mut relation = component("fixture.service", "service_link", &["a", "b"]);
    relation["service_link"] = json!({"scope":"device","from_terminal":"a","to_terminal":"b","medium":"memory","bidirectional":true,"resources":["memory_service"]});
    fs::write(path.join("devices.json"),json!({"format":"computwin.specifications.v1", "components":[host, component("fixture.cpu","cpu",&["memory"]),component("fixture.memory","memory",&["dram"]),relation]}).to_string()).unwrap();
    fs::write(path.join("design.json"),json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],"specifications":["devices.json"]}).to_string()).unwrap();
}
#[test]
fn configured_service_relation_preserves_resources_without_physical_invention() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path());
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert_eq!(compiled.fabric.computes.len(), 1);
    assert!(compiled.fabric.connections.is_empty() && compiled.fabric.connectors.is_empty());
    let view = compiled.fabric.internal_topology.as_ref().unwrap();
    assert_eq!(view.instances.len(), 1);
    let instance = &view.instances[0];
    assert_eq!(instance.owner_path, "host");
    assert_eq!(instance.topology.components.len(), 2);
    assert_eq!(instance.topology.links.len(), 1);
    let link = &instance.topology.links[0];
    assert_eq!(link.id, "link");
    assert_eq!(
        (&*link.from.component, link.from.port.as_deref()),
        ("cpu", Some("memory"))
    );
    assert_eq!(
        (&*link.to.component, link.to.port.as_deref()),
        ("memory", Some("dram"))
    );
    assert_eq!(link.resources, ["memory_service"]);
    assert_eq!(link.medium, "memory");
    assert!(link.bidirectional);
    assert_eq!(instance.topology.resources.len(), 2);
    assert_eq!(
        instance
            .topology
            .resources
            .iter()
            .find(|r| r.id == "memory_service")
            .unwrap()
            .capacity_bytes_per_second,
        Some(800000000)
    );
    assert_eq!(
        instance
            .topology
            .resources
            .iter()
            .find(|r| r.id == "nic_service")
            .unwrap()
            .capacity_bytes_per_second,
        None
    );
}

use crate::fabric_analysis::{placement_violations, port_use_violations};
use crate::machines_analysis::{manifest_specs, root, spec_rack_units};
use fabric_model::FabricDef;

/// One configured service machine (RT-ARCH-809): the stage netlist is read from
/// `libraries/devices/service_machines.v` (`stage_X(.a(w_<component>_<port>),.b(...))`); every
/// fact a stage, host, cable or datacenter carries comes from the specification that authors it.
struct Machine {
    project: &'static str,
    prefix: &'static str,
    /// `(stage, (component, port) of a, (component, port) of b)`.
    stages: &'static [(
        &'static str,
        (&'static str, &'static str),
        (&'static str, &'static str),
    )],
    /// Rack unit the Tcl constraints give every device.
    slot: u32,
}

const C_LAYOUT: Machine = Machine {
    project: "c-layout-machine",
    prefix: "configured.c-layout-machine",
    stages: &[
        ("cpu_memory", ("cpu", "memory"), ("memory", "dram")),
        ("cpu_nic", ("cpu", "io"), ("nic", "pcie")),
        ("nic_forwarding", ("nic", "pcie"), ("nic", "fabric")),
    ],
    slot: 4,
};
const HDD_STREAM: Machine = Machine {
    project: "hdd-stream",
    prefix: "configured.hdd-stream",
    stages: &[
        ("disk_service", ("hdd", "media"), ("hdd", "sata")),
        ("sata", ("hdd", "sata"), ("controller", "sata")),
        ("controller", ("controller", "sata"), ("controller", "pcie")),
        ("storage_pcie", ("controller", "pcie"), ("root", "storage")),
        ("root_storage", ("root", "storage"), ("root", "memory")),
        (
            "host_memory",
            ("root", "memory"),
            ("memory_controller", "io"),
        ),
        (
            "memory_controller",
            ("memory_controller", "io"),
            ("memory_controller", "dram"),
        ),
        ("memory", ("memory_controller", "dram"), ("dram", "bank")),
        ("root_nic", ("root", "memory"), ("root", "bridge")),
        ("bridge_up", ("root", "bridge"), ("bridge", "upstream")),
        ("bridge", ("bridge", "upstream"), ("bridge", "downstream")),
        ("bridge_down", ("bridge", "downstream"), ("nic", "pcie")),
        ("nic", ("nic", "pcie"), ("nic", "fabric")),
    ],
    slot: 10,
};

/// The datacenter of both machines: compute racks A and B each hold `machine/host`, network rack N
/// holds `leaf`; fiber `uplink_<R>` joins host R's nic0 to leaf port p<i> in order.
const HOSTS: [&str; 2] = ["A", "B"];

fn literal(v: &Value) -> Option<u64> {
    v["value"]["literal"].as_u64()
}

/// Service, wiring and placement invariants of a machine datacenter against its specifications
/// and Tcl. Returns the violations.
fn service_violations(
    m: &Machine,
    f: &FabricDef,
    specs: &BTreeMap<String, Value>,
    dc: &str,
) -> Vec<String> {
    let mut bad = Vec::new();
    let spec = |name: &str| &specs[&format!("{}.{name}.v1", m.prefix)];
    let Some(topology) = f.internal_topology.as_ref() else {
        return vec!["no internal topology".into()];
    };
    let host_spec = spec("host");
    let want_resources: BTreeMap<String, Option<u64>> = host_spec["service_resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["id"].as_str().unwrap().to_owned(),
                literal(&r["capacity"]),
            )
        })
        .collect();
    let owners: Vec<String> = HOSTS
        .iter()
        .map(|h| format!("{dc}/{h}/machine/host"))
        .collect();
    if topology
        .instances
        .iter()
        .map(|i| &i.owner_path)
        .collect::<Vec<_>>()
        != owners.iter().collect::<Vec<_>>()
    {
        bad.push("instances are not the hosts".into());
    }
    for i in &topology.instances {
        let t = &i.topology;
        let got: BTreeMap<_, _> = t
            .resources
            .iter()
            .map(|r| (r.id.clone(), r.capacity_bytes_per_second))
            .collect();
        if got != want_resources || got.len() != t.resources.len() {
            bad.push(format!(
                "{} resources differ from the host specification",
                i.owner_path
            ));
        }
        if t.links.len() != m.stages.len() {
            bad.push(format!(
                "{} has {} links for {} stages",
                i.owner_path,
                t.links.len(),
                m.stages.len()
            ));
        }
        for (stage, a, b) in m.stages {
            let link = &spec(&format!("stage.{stage}"))["service_link"];
            let found = t
                .links
                .iter()
                .find(|l| l.id == link["id"].as_str().unwrap());
            let strs = |v: &Value| -> Vec<String> {
                v.as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s.as_str().unwrap().to_owned())
                    .collect()
            };
            match found {
                Some(l)
                    if (l.from.component.as_str(), l.from.port.as_deref()) == (a.0, Some(a.1))
                        && (l.to.component.as_str(), l.to.port.as_deref()) == (b.0, Some(b.1))
                        && l.medium == link["medium"].as_str().unwrap()
                        && l.bidirectional == link["bidirectional"].as_bool().unwrap()
                        && l.resources == strs(&link["resources"]) => {}
                other => bad.push(format!("{} link {stage} is {other:?}", i.owner_path)),
            }
            if let Some(l) = found {
                if l.resources.iter().any(|r| !want_resources.contains_key(r)) {
                    bad.push(format!(
                        "{} link {stage} uses an undeclared resource",
                        i.owner_path
                    ));
                }
            }
        }
        for c in &t.components {
            let want = c
                .specification_id
                .as_ref()
                .and_then(|id| specs.get(id))
                .map(|s| {
                    (
                        s["pcie"]["generation"].as_u64(),
                        s["pcie"]["lanes"].as_u64(),
                    )
                });
            let got = c
                .pcie
                .as_ref()
                .map(|p| (p.generation.map(u64::from), p.lanes.map(u64::from)));
            if got.is_some() != want.is_some_and(|w| w != (None, None))
                || got.is_some() && got != want
            {
                bad.push(format!(
                    "{} pcie {got:?} differs from its specification {want:?}",
                    c.id
                ));
            }
        }
        if i.bindings.len() != 1
            || i.bindings[0].endpoint.component != "nic"
            || i.bindings[0].endpoint.port.as_deref() != Some("fabric")
            || i.bindings[0].fabric_port_path != format!("{}/nic0", i.owner_path)
        {
            bad.push(format!("{} must bind nic.fabric to its nic0", i.owner_path));
        }
    }
    // Fabric level: leaf p<i> faces host <i>; each cable carries the fabric's shared resource.
    let cable = spec("fiber");
    let leaf = format!("{dc}/N/leaf");
    let shared: Vec<String> = cable["fabric_service_resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_owned())
        .collect();
    let dc_resources: BTreeMap<String, Option<u64>> = spec("datacenter")["service_resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["id"].as_str().unwrap().to_owned(),
                literal(&r["capacity"]),
            )
        })
        .collect();
    let fabric_resources: BTreeMap<_, _> = topology
        .fabric
        .resources
        .iter()
        .map(|r| (r.id.clone(), r.capacity_bytes_per_second))
        .collect();
    if fabric_resources != dc_resources || shared.iter().any(|s| !dc_resources.contains_key(s)) {
        bad.push("fabric resources differ from the datacenter specification".into());
    }
    let wire = |h: usize| (format!("{}/nic0", owners[h]), format!("{leaf}/p{h}"));
    let ann: Vec<_> = topology
        .fabric
        .links
        .iter()
        .map(|l| {
            (
                (l.from_port.clone(), l.to_port.clone()),
                l.resources.clone(),
            )
        })
        .collect();
    if ann
        != (0..HOSTS.len())
            .map(|h| (wire(h), shared.clone()))
            .collect::<Vec<_>>()
    {
        bad.push("fabric link annotations differ from the cables".into());
    }
    let fl: Vec<_> = topology
        .fabric_links
        .iter()
        .map(|l| {
            (
                l.id.clone(),
                (l.from_port.clone(), l.to_port.clone()),
                l.resources.clone(),
            )
        })
        .collect();
    let want_fl: Vec<_> = (0..HOSTS.len())
        .map(|h| (format!("{dc}/uplink_{}", HOSTS[h]), wire(h), shared.clone()))
        .collect();
    if fl != want_fl {
        bad.push("fabric links differ from the cables".into());
    }
    let transit = &spec("fabric_transit")["service_link"];
    let want_transit = (
        transit["id"].as_str().unwrap().to_owned(),
        format!("{leaf}/p0"),
        format!("{leaf}/p1"),
        transit["bidirectional"].as_bool().unwrap(),
        transit["resources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().to_owned())
            .collect::<Vec<_>>(),
    );
    let got_transits: Vec<_> = topology
        .fabric
        .transits
        .iter()
        .map(|t| {
            (
                t.id.clone(),
                t.from_port.clone(),
                t.to_port.clone(),
                t.bidirectional,
                t.resources.clone(),
            )
        })
        .collect();
    if got_transits != [want_transit] {
        bad.push("fabric transit differs from its specification".into());
    }
    // Physical: two hosts and one leaf, two cables with the specified length, strands and medium.
    if (f.computes.len(), f.switches.len(), f.connections.len()) != (HOSTS.len(), 1, HOSTS.len()) {
        bad.push("wrong device or cable count".into());
    }
    let length_mm = literal(&cable["facts"]["length"]).unwrap();
    let strands = cable["cable"]["positions"]["literal"].as_u64().unwrap();
    for (h, c) in f.connections.iter().enumerate() {
        let (a, b) = wire(h);
        let length_ok = c
            .length_nm
            .is_some_and(|l| l.whole(fabric_model::LengthUnit::Millimeters) == Some(length_mm));
        if (c.src_path.as_str(), c.dst_path.as_str()) != (a.as_str(), b.as_str())
            || !length_ok
            || u64::from(c.positions) != strands
            || format!("{:?}", c.medium).to_lowercase() != "fiber"
        {
            bad.push(format!(
                "cable {h} is not the specified {length_mm} mm fiber {a} -> {b}"
            ));
        }
    }
    bad.extend(port_use_violations(f));
    let origins = BTreeMap::from([
        (format!("{dc}/A"), [0.0, 0.0, 0.0]),
        (format!("{dc}/B"), [2000.0, 0.0, 0.0]),
        (format!("{dc}/N"), [1000.0, 0.0, 2000.0]),
    ]);
    let mut devices: Vec<String> = owners.clone();
    devices.push(leaf.clone());
    let placed: Vec<&String> = f.device_rack_placements.keys().collect();
    let mut sorted = devices.clone();
    sorted.sort();
    if placed != sorted.iter().collect::<Vec<_>>() {
        bad.push("placed devices differ from the hosts and the leaf".into());
    }
    for d in &devices {
        // The rack is the second scope of the path: `<dc>/<rack>/...`.
        let rack = d.split('/').take(2).collect::<Vec<_>>().join("/");
        let unit = |id: &str| {
            let spec_id = f
                .device_hardware_facts
                .get(id)
                .map(|h| h.specification_id.as_str());
            spec_id.and_then(|s| specs.get(s)).and_then(spec_rack_units)
        };
        let height = f
            .computes
            .iter()
            .find(|c| &c.path == d)
            .and_then(|c| c.height_u)
            .or_else(|| {
                f.switches
                    .iter()
                    .find(|s| &s.path == d)
                    .and_then(|s| s.height_u)
            });
        let want_height = unit(d).or_else(|| {
            spec("leaf")["facts"]["rack_units"]["value"]["literal"]
                .as_u64()
                .map(|v| v as u32)
        });
        match f.device_rack_placements.get(d) {
            Some(p)
                if p.start_u == m.slot
                    && Some(p.height_u) == height
                    && height == want_height
                    && p.rack_path == rack => {}
            other => bad.push(format!(
                "{d} placement {other:?} differs from the service layout slot {}",
                m.slot
            )),
        }
    }
    bad.extend(placement_violations(f));
    if f.racks.iter().map(|r| &r.id).collect::<Vec<_>>() != origins.keys().collect::<Vec<_>>() {
        bad.push("racks differ from the service layout".into());
    }
    for r in &f.racks {
        let want_type = if r.id.ends_with("/N") {
            "network_rack"
        } else {
            "compute_rack"
        };
        let units = specs.get(&r.rack_type).and_then(spec_rack_units);
        if r.rack_type != format!("{}.{want_type}.v1", m.prefix)
            || units != spec_rack_units(spec(want_type))
        {
            bad.push(format!("rack {} has type {}", r.id, r.rack_type));
        }
        match (origins.get(&r.id), &r.position_3d) {
            (Some(mm), Some(p)) if [p.x * 1000.0, p.y * 1000.0, p.z * 1000.0] == *mm => {}
            _ => bad.push(format!("rack {} is not at its authored origin", r.id)),
        }
        if units.is_none_or(|u| m.slot + 1 > u + 1) {
            bad.push(format!("slot {} does not fit rack {}", m.slot, r.id));
        }
    }
    if f.computes.iter().any(|c| c.position_3d.is_some())
        || f.switches.iter().any(|c| c.position_3d.is_some())
    {
        bad.push("a device coordinate is invented".into());
    }
    bad
}

fn service_mutations() -> Vec<(&'static str, Box<dyn Fn(&mut FabricDef)>)> {
    type T = fabric_model::internal_topology::InternalTopologyView;
    fn t(f: &mut FabricDef) -> &mut T {
        f.internal_topology.as_mut().unwrap()
    }
    vec![
        (
            "link resources cleared",
            Box::new(|f| t(f).instances[0].topology.links[0].resources.clear()),
        ),
        (
            "wrong capacity",
            Box::new(|f| {
                t(f).instances[0].topology.resources[0].capacity_bytes_per_second = Some(7)
            }),
        ),
        (
            "link direction",
            Box::new(|f| t(f).instances[0].topology.links[0].bidirectional = false),
        ),
        (
            "link endpoint port",
            Box::new(|f| t(f).instances[0].topology.links[0].to.port = Some("changed".into())),
        ),
        (
            "link endpoint swapped",
            Box::new(|f| {
                let l = &mut t(f).instances[0].topology.links[0];
                std::mem::swap(&mut l.from, &mut l.to);
            }),
        ),
        (
            "link removed",
            Box::new(|f| {
                t(f).instances[1].topology.links.pop();
            }),
        ),
        (
            "resource removed",
            Box::new(|f| {
                t(f).instances[0].topology.resources.pop();
            }),
        ),
        (
            "transit resources cleared",
            Box::new(|f| t(f).fabric.transits[0].resources.clear()),
        ),
        (
            "transit not bidirectional",
            Box::new(|f| t(f).fabric.transits[0].bidirectional = false),
        ),
        (
            "fabric annotation cleared",
            Box::new(|f| t(f).fabric.links[0].resources.clear()),
        ),
        (
            "fabric link resources cleared",
            Box::new(|f| t(f).fabric_links[0].resources.clear()),
        ),
        (
            "fabric capacity",
            Box::new(|f| t(f).fabric.resources[0].capacity_bytes_per_second = Some(1)),
        ),
        (
            "pcie fact",
            Box::new(|f| {
                let c = t(f).instances[0]
                    .topology
                    .components
                    .iter_mut()
                    .find(|c| c.pcie.is_some())
                    .unwrap();
                c.pcie.as_mut().unwrap().generation = Some(5);
            }),
        ),
        (
            "binding to the other host",
            Box::new(|f| {
                let p = t(f).instances[0].bindings[0]
                    .fabric_port_path
                    .replace("/A/", "/B/");
                t(f).instances[0].bindings[0].fabric_port_path = p;
            }),
        ),
        (
            "cable swapped",
            Box::new(|f| {
                let a = f.connections[0].dst_path.clone();
                f.connections[0].dst_path = f.connections[1].dst_path.clone();
                f.connections[1].dst_path = a;
            }),
        ),
        (
            "cable length",
            Box::new(|f| {
                f.connections[0].length_nm = f.connections[0]
                    .length_nm
                    .map(|l| l.checked_add(l).unwrap())
            }),
        ),
        (
            "cable strands",
            Box::new(|f| f.connections[1].positions += 1),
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
            "rack moved",
            Box::new(|f| f.racks[0].position_3d.as_mut().unwrap().x += 0.5),
        ),
        (
            "device in the wrong rack",
            Box::new(|f| {
                let k = f.device_rack_placements.keys().next().unwrap().clone();
                f.device_rack_placements.get_mut(&k).unwrap().rack_path = "elsewhere".into();
            }),
        ),
    ]
}

fn original_case(m: &Machine, dc: &str) {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use fabric_model::optical::ConstraintMode;
    use rusqlite::Connection;

    let dir = root().join("examples/designs").join(m.project);
    let native = crate::phys::build(&dir.join("design.v")).unwrap();
    let specs = manifest_specs(&dir.join("design.json"));
    let check = |f: &FabricDef| service_violations(m, f, &specs, dc);
    let clean = check(&native.fabric);
    assert!(clean.is_empty(), "{}: {clean:?}", m.project);

    let expanded = term_track::with_cx(&dir.join("design.v"), |cx| {
        let model = fabric_engine::build::term_lower(cx).map_err(|e| format!("{e:#}"))?;
        fabric_engine::build::expand::expand_rows(&model).map_err(|e| format!("{e:#}"))
    })
    .unwrap_or_else(|e| panic!("{}: {e}", m.project));
    assert_eq!(
        serde_json::to_value(&expanded.internal_topology).unwrap(),
        serde_json::to_value(&native.fabric.internal_topology).unwrap(),
        "{}: term-lowered internal topology must match archived topology",
        m.project
    );
    for change in 0..3 {
        let mut broken = native.fabric.clone();
        let view = broken.internal_topology.as_mut().unwrap();
        match change {
            0 => view.fabric.transits[0].bidirectional = false,
            1 => view.fabric.links[0].resources.clear(),
            _ => view.fabric_links[0].resources.clear(),
        }
        assert_ne!(
            serde_json::to_value(&expanded.internal_topology).unwrap(),
            serde_json::to_value(&broken.internal_topology).unwrap(),
            "{}: broken model {change} matched term-lowered topology",
            m.project
        );
        assert!(
            !check(&broken).is_empty(),
            "{}: broken model {change} passed service_violations",
            m.project
        );
    }
    // The product's own checks on the built model.
    native
        .fabric
        .internal_topology
        .as_ref()
        .unwrap()
        .validate_fabric(&native.fabric)
        .unwrap();
    let view =
        fabric_engine::materialization::materialize(&native.fabric, Default::default()).unwrap();
    assert!(fabric_trust::validate_materialized(&native.fabric, &view).is_empty());
    // Deliberate changes: the same checks observe incidence, direction, capacity and scope.
    for (name, mutate) in service_mutations() {
        let mut wrong = native.fabric.clone();
        mutate(&mut wrong);
        assert!(
            !check(&wrong).is_empty(),
            "{}: mutation `{name}` was not rejected",
            m.project
        );
    }
    let (_reopened, restored) = native.reopen().unwrap();
    assert!(check(&restored.fabric).is_empty());
    assert_eq!(
        serde_json::to_value(&native.fabric).unwrap(),
        serde_json::to_value(&restored.fabric).unwrap()
    );

    let spec_tampers: [(&str, fn(&mut Value)); 6] = [
        ("host", |s| {
            s["service_resources"][0]["capacity"]["value"]["literal"] = json!(7);
        }),
        ("stage", |s| {
            s["service_link"]["resources"] = json!([]);
        }),
        ("fabric_transit", |s| {
            s["service_link"]["bidirectional"] = json!(false);
        }),
        ("fiber", |s| {
            s["fabric_service_resources"] = json!([]);
        }),
        ("datacenter", |s| {
            s["service_resources"][0]["capacity"]["value"]["literal"] = json!(1);
        }),
        ("pcie", |s| {
            s["pcie"]["generation"] = json!(5);
        }),
    ];
    for (kind, edit) in spec_tampers {
        let target_id = match kind {
            "host" => format!("{}.host.v1", m.prefix),
            "stage" => format!("{}.stage.{}.v1", m.prefix, m.stages[0].0),
            "fabric_transit" => format!("{}.fabric_transit.v1", m.prefix),
            "fiber" => format!("{}.fiber.v1", m.prefix),
            "datacenter" => format!("{}.datacenter.v1", m.prefix),
            _ => native
                .component_specifications
                .iter()
                .find(|(_, v)| !v["pcie"].is_null())
                .unwrap()
                .0
                .clone(),
        };
        let copy = native.clone_archive();
        {
            let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            let mut forged = native.component_specifications[&target_id].clone();
            edit(&mut forged);
            db.execute(
                "UPDATE component_specification SET value = ?1 WHERE id = ?2",
                rusqlite::params![forged.to_string(), target_id],
            )
            .unwrap();
        }
        assert!(
            physical::open_archive(copy.path()).is_err(),
            "unresealed {kind} tamper accepted"
        );
        crate::phys::reseal(copy.path());
        let (_seal, db) = physical::open_archive(copy.path()).unwrap();
        assert!(
            physical::load_primary(&db).is_err(),
            "resealed {kind} specification tamper accepted"
        );
    }

    let copy = native.clone_archive();
    {
        let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        let rows_deleted = db
            .execute(
                "DELETE FROM physical_fact WHERE collection = 'internal_topology.instances'",
                [],
            )
            .unwrap();
        assert!(rows_deleted > 0);
    }
    assert!(physical::open_archive(copy.path()).is_err());
    let forged_seal = crate::phys::reseal(copy.path());
    let replay = tempfile::tempdir().unwrap();
    assert!(physical::rebuild_matching_with(
        &dir.join("design.v"),
        replay.path(),
        ConstraintMode::Strict,
        &forged_seal,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
    .is_err());
}
#[test]
fn c_layout_service_model_follows_its_specifications_and_netlist() {
    original_case(&C_LAYOUT, "Lab");
}
#[test]
fn hdd_stream_service_model_follows_its_specifications_and_netlist() {
    original_case(&HDD_STREAM, "DC");
}

#[test]
fn service_projection_rejects_unowned_resources_and_missing_exact_endpoints() {
    for case in 0..4 {
        let dir = tempfile::tempdir().unwrap();
        project(dir.path());
        let specpath = dir.path().join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&specpath).unwrap()).unwrap();
        let expected = match case {
            0 => {
                specs["components"][3]["service_link"]["resources"] =
                    json!(["other_owner_capacity"]);
                "unknown owner-local service resource"
            }
            1 => {
                let path = dir.path().join("design.v");
                let hdl = fs::read_to_string(&path).unwrap().replace(
                    "service link(.a(a),.b(b));",
                    "wire unbound; service link(.a(a),.b(unbound));",
                );
                fs::write(path, hdl).unwrap();
                "exactly one real terminal"
            }
            2 => {
                let path = dir.path().join("design.v");
                let hdl = fs::read_to_string(&path)
                    .unwrap()
                    .replace("service link(.a(a),.b(b));", "service link(.a(a),.b(a));");
                fs::write(path, hdl).unwrap();
                "duplicate endpoints"
            }
            3 => {
                // The relation's other end is the owner's own port: the one real terminal on that
                // net is the owner itself, which no endpoint of a relation may be.
                let path = dir.path().join("design.v");
                let hdl = fs::read_to_string(&path)
                    .unwrap()
                    .replace("module host;", "module host(inout wire io);")
                    .replace("service link(.a(a),.b(b));", "service link(.a(a),.b(io));")
                    .replace(
                        "module design; host host(); endmodule",
                        "module design; wire x; host host(.io(x)); endmodule",
                    );
                fs::write(path, hdl).unwrap();
                specs["components"][0]["terminals"] =
                    json!([{"id": "io", "modes": [], "logical_index": 0}]);
                specs["components"][0]["interfaces"] = json!({"io": {"direction":"inout", "granularity":"link", "binding":{"kind":"fixed", "terminals":["io"]}, "required":false}});
                "service endpoint is outside typed resource owner"
            }
            _ => unreachable!(),
        };
        fs::write(specpath, serde_json::to_vec(&specs).unwrap()).unwrap();
        let error = format!(
            "{:#}",
            crate::phys::build(&dir.path().join("design.v"))
                .err()
                .unwrap()
        );
        assert!(error.contains(expected), "case {case}: {error}");
        // The term track refuses the same project with the same words (RT-ARCH-814 step 4b.5d,
        // mutations 1 and 2 and the relation checks).
        let term = term_track::term_error(&dir.path().join("design.v"))
            .unwrap_or_else(|| panic!("case {case}: the term track builds it"));
        assert!(term.contains(expected), "case {case}: {term}");
    }
}

/// A copy of `examples/designs/<name>` in a temporary tree (`examples/designs/<name>` under it,
/// with `libraries` linked beside, so that the manifest's relative library directories resolve),
/// after `edit` has changed its specifications and its source. Returns the tree and the project.
fn staged(
    name: &str,
    edit: impl FnOnce(&mut Value, &mut String),
) -> (tempfile::TempDir, std::path::PathBuf) {
    let from = root().join("examples/designs").join(name);
    let tree = tempfile::tempdir().unwrap();
    let dir = tree.path().join("examples/designs").join(name);
    fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(root().join("libraries"), tree.path().join("libraries")).unwrap();
    for entry in fs::read_dir(&from).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
        }
    }
    let specpath = dir.join("specifications.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&specpath).unwrap()).unwrap();
    let mut hdl = fs::read_to_string(dir.join("design.v")).unwrap();
    edit(&mut specs, &mut hdl);
    fs::write(specpath, serde_json::to_vec(&specs).unwrap()).unwrap();
    fs::write(dir.join("design.v"), hdl).unwrap();
    (tree, dir)
}

/// Both tracks refuse the project with `words`.
fn both_refuse(dir: &Path, words: &str) {
    let design = dir.join("design.v");
    let archive = format!("{:#}", crate::phys::build(&design).err().unwrap());
    assert!(archive.contains(words), "archive: {archive}");
    let term = term_track::term_error(&design).expect("the term track refuses");
    assert!(term.contains(words), "term track: {term}");
}

/// A transit whose two ends are on two switches is refused (RT-ARCH-814 step 4b.5d, mutation 3).
#[test]
fn a_fabric_transit_across_two_switches_is_refused_by_both_tracks() {
    let (_tree, dir) = staged("c-layout-machine", |_, hdl| {
        *hdl = r#"
(* rt_spec="configured.c-layout-machine.datacenter.v1" *)
module two_leaf_datacenter();
  wire n0,n1,p0,p1,q0,q1;
  rt_service_c_compute_rack A(.nic0(n0));
  rt_service_c_compute_rack B(.nic0(n1));
  rt_service_c_network_rack N(.p0(p0),.p1(p1));
  rt_service_c_network_rack N2(.p0(q0),.p1(q1));
  rt_service_c_fiber uplink_A(.a(n0),.b(p0));
  rt_service_c_fiber uplink_B(.a(n1),.b(p1));
  rt_service_c_transit leaf_forwarding(.a(p0),.b(q0));
endmodule
module design; two_leaf_datacenter Lab(); endmodule
"#
        .into();
    });
    both_refuse(
        &dir,
        "fabric transit requires distinct terminals on one switch",
    );
}

/// A cable that carries another datacenter's resource is refused, the one in its own datacenter
/// is not (RT-ARCH-814 step 4b.5d, mutation 5, on a project with two datacenters).
#[test]
fn a_cable_annotated_with_another_datacenters_resource_is_refused_by_both_tracks() {
    let (_tree, dir) = staged("c-layout-machine", |specs, hdl| {
        let components = specs["components"].as_array_mut().unwrap();
        let mut other = components
            .iter()
            .find(|c| c["kind"] == "datacenter")
            .unwrap()
            .clone();
        other["id"] = json!("configured.c-layout-machine.other_datacenter.v1");
        other["service_resources"][0]["id"] = json!("other_fabric");
        let fiber = components
            .iter_mut()
            .find(|c| c["kind"] == "cable")
            .unwrap();
        fiber["fabric_service_resources"] = json!(["other_fabric"]);
        components.push(other);
        *hdl = r#"
(* rt_spec="configured.c-layout-machine.other_datacenter.v1" *)
module other_datacenter(); endmodule
module design; rt_service_c_datacenter Lab(); other_datacenter Other(); endmodule
"#
        .into();
    });
    both_refuse(
        &dir,
        "physical cable references another service resource owner",
    );
}

/// An annotation on a cable of a passive path is refused (RT-ARCH-814 step 4b.5d, mutation 4): the
/// `datacenter` design routes every cable through patch panels.
#[test]
fn an_annotated_cable_on_a_passive_path_is_refused_by_both_tracks() {
    let (_tree, dir) = staged("datacenter", |specs, _| {
        let components = specs["components"].as_array_mut().unwrap();
        let datacenter = components
            .iter_mut()
            .find(|c| c["kind"] == "datacenter")
            .unwrap();
        datacenter["service_resources"] = json!([{"id": "shared", "capacity": {"value": {"literal": 1_000_000_000}, "unit": "bytes_per_second"}}]);
        let fiber = components
            .iter_mut()
            .find(|c| c["kind"] == "cable")
            .unwrap();
        fiber["fabric_service_resources"] = json!(["shared"]);
    });
    both_refuse(
        &dir,
        "service annotations on passive segments are unsupported",
    );
}

/// A PCIe fact that contradicts a PCIe mode of the same component is refused (RT-ARCH-814 step
/// 4b.5d, mutation 6).
#[test]
fn a_pcie_fact_that_contradicts_the_terminal_mode_is_refused_by_both_tracks() {
    let (_tree, dir) = staged("hdd-stream", |specs, _| {
        let bridge = specs["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "configured.hdd-stream.component.bridge.v1")
            .unwrap();
        bridge["modes"] = json!([{"id": "pcie5", "protocol": "pcie", "generation": 5, "lanes": {"literal": 8}, "rate_bps": null}]);
    });
    both_refuse(
        &dir,
        "component PCIe facts contradict a declared terminal mode",
    );
}

#[test]
fn source_free_service_capacity_rechecks_exact_captured_parameter_binding() {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use rusqlite::Connection;

    let dir = tempfile::tempdir().unwrap();
    project(dir.path());
    let hdl = dir.path().join("design.v");
    fs::write(
        &hdl,
        fs::read_to_string(&hdl).unwrap().replace(
            "module host;",
            "module host #(parameter CAPACITY=800000000);",
        ),
    )
    .unwrap();
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    specs["components"][0]["service_resources"][0]["capacity"]["value"] =
        json!({"parameter":"CAPACITY"});
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let compiled = crate::phys::build(&hdl).unwrap();
    drop(dir);
    let (_reopened, restored) = compiled.reopen().unwrap();
    let bound_host = fabric_engine::verilog_persistence::bound_from_tables(
        &restored.component_specifications,
        &restored.component_bindings,
        &restored.components["host"],
    )
    .unwrap();
    assert_eq!(
        bound_host.service_resources["memory_service"].value,
        Some(800_000_000)
    );
    assert_eq!(bound_host.service_resources["nic_service"].value, None);

    let host_binding_id = compiled.component_ids["host"].clone();
    for tamper_kind in 0..2 {
        let copy = compiled.clone_archive();
        {
            let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            let mut forged = compiled.component_bindings[&host_binding_id].clone();
            if tamper_kind == 0 {
                forged["service_resources"]["memory_service"]["value"] = json!(400_000_000);
            } else {
                forged["service_resources"]["memory_service"]["value"] = json!(7);
            }
            db.execute(
                "UPDATE component_binding SET value = ?1 WHERE id = ?2",
                rusqlite::params![forged.to_string(), host_binding_id],
            )
            .unwrap();
        }
        assert!(physical::open_archive(copy.path()).is_err());
        crate::phys::reseal(copy.path());
        let (_seal, db) = physical::open_archive(copy.path()).unwrap();
        assert!(physical::load_primary(&db).is_err());
    }
}

/// RT-ARCH-1003 (R5, encode check 25): the term build lifts the refusal of the service bindings
/// check only if every fault class it reports is caught by `term_lower`, in the flat words. Each
/// case below is one minimal project with one fault, refused by both tracks with the same words;
/// the clean project is built by both. The classes that need a tampered persisted model (the
/// `persisted ... differs` messages of `validate_with_projection`) cannot be authored: the rows are
/// the projection itself on both tracks.
#[test]
fn every_authorable_service_fault_is_refused_by_both_tracks_with_the_same_words() {
    // The clean project: built by the physical archive track and by the term track.
    let clean = tempfile::tempdir().unwrap();
    project(clean.path());
    crate::phys::build(&clean.path().join("design.v")).unwrap();
    assert_eq!(term_track::term_error(&clean.path().join("design.v")), None);

    type Edit = fn(&mut Value, &mut String);
    let cases: [(&str, &str, Edit); 5] = [
        (
            "a capacity of zero",
            // Refused when the specifications are read, by both tracks alike.
            "must be positive",
            |specs, _| {
                specs["components"][0]["service_resources"][0]["capacity"]["value"] =
                    json!({"literal": 0});
            },
        ),
        (
            "one resource named twice on one relation",
            // Refused when the specifications are read, by both tracks alike.
            "duplicate service reference",
            |specs, _| {
                specs["components"][3]["service_link"]["resources"] =
                    json!(["memory_service", "memory_service"]);
            },
        ),
        (
            "a relation outside every device",
            "has no explicit typed resource owner",
            |_, hdl| {
                *hdl = r#"
(* blackbox, rt_spec="fixture.cpu" *) module cpu(inout wire memory); endmodule
(* blackbox, rt_spec="fixture.memory" *) module memory(inout wire dram); endmodule
(* blackbox, rt_spec="fixture.service" *) module service(inout wire a,b); endmodule
(* rt_spec="fixture.host" *) module host; endmodule
module design;
 wire a,b;
 host host();
 cpu cpu(.memory(a)); memory memory(.dram(b));
 service link(.a(a),.b(b));
endmodule
"#
                .into();
            },
        ),
        (
            // The net of the relation's end meets the nested device's port and the part inside it:
            // two real terminals. (`service relation crosses device resource owners` is reached
            // only through such a net, which this check refuses first: it cannot be authored.)
            "a relation whose end lies in a device nested in its owner",
            "service relation endpoint must select exactly one real terminal",
            |specs, hdl| {
                let mut inner = component("fixture.inner", "computer", &["x"]);
                inner["terminals"] = json!([{"id": "x", "modes": [], "logical_index": 0}]);
                specs["components"].as_array_mut().unwrap().push(inner);
                *hdl = r#"
(* blackbox, rt_spec="fixture.cpu" *) module cpu(inout wire memory); endmodule
(* blackbox, rt_spec="fixture.memory" *) module memory(inout wire dram); endmodule
(* blackbox, rt_spec="fixture.service" *) module service(inout wire a,b); endmodule
(* rt_spec="fixture.inner" *) module inner(inout wire x); cpu cpu(.memory(x)); endmodule
(* rt_spec="fixture.host" *) module host;
 wire a,b;
 inner inner(.x(a)); memory memory(.dram(b));
 service link(.a(a),.b(b));
endmodule
module design; host host(); endmodule
"#
                .into();
            },
        ),
        (
            "a relation resource the owner does not declare",
            "unknown owner-local service resource",
            |specs, _| {
                specs["components"][3]["service_link"]["resources"] = json!(["not_declared"]);
            },
        ),
    ];
    let mut wrong = Vec::new();
    for (name, words, edit) in cases {
        let dir = tempfile::tempdir().unwrap();
        project(dir.path());
        let specpath = dir.path().join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&specpath).unwrap()).unwrap();
        let hdlpath = dir.path().join("design.v");
        let mut hdl = fs::read_to_string(&hdlpath).unwrap();
        edit(&mut specs, &mut hdl);
        fs::write(&specpath, serde_json::to_vec(&specs).unwrap()).unwrap();
        fs::write(&hdlpath, hdl).unwrap();
        match crate::phys::build(&hdlpath) {
            Err(e) if format!("{e:#}").contains(words) => {}
            Err(e) => wrong.push(format!("{name}: archive refuses with other words: {e:#}")),
            Ok(_) => wrong.push(format!("{name}: the archive track builds it")),
        }
        match term_track::term_error(&hdlpath) {
            Some(e) if e.contains(words) => {}
            Some(e) => wrong.push(format!("{name}: term track refuses with other words: {e}")),
            None => wrong.push(format!("{name}: the term track builds it")),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A second datacenter that declares a resource of the same id as the first: the fabric resource
/// identity is ambiguous, on both tracks.
#[test]
fn two_datacenters_declaring_one_fabric_resource_are_refused_by_both_tracks() {
    let (_tree, dir) = staged("c-layout-machine", |specs, hdl| {
        let components = specs["components"].as_array_mut().unwrap();
        let mut other = components
            .iter()
            .find(|c| c["kind"] == "datacenter")
            .unwrap()
            .clone();
        other["id"] = json!("configured.c-layout-machine.other_datacenter.v1");
        components.push(other);
        *hdl = r#"
(* rt_spec="configured.c-layout-machine.other_datacenter.v1" *)
module other_datacenter(); endmodule
module design; rt_service_c_datacenter Lab(); other_datacenter Other(); endmodule
"#
        .into();
    });
    both_refuse(&dir, "ambiguous global fabric service resource identity");
}

/// RT-ARCH-1046: the service bindings of a class (`services::class_bindings`: typed paths,
/// parameters and relation ends relative to the term, no placement listed) equal the flat
/// `service_bindings` of every placement of the class: the flat entries under the placement, with
/// the placement's path taken off.
#[test]
fn the_service_bindings_of_a_class_equal_the_flat_ones_at_every_placement() {
    for name in ["c-layout-machine", "hdd-stream"] {
        let design = root().join(format!("examples/designs/{name}/design.v"));
        let checked = term_track::with_cx(&design, |cx| {
            let model = fabric_engine::build::term_lower(cx).map_err(|e| format!("{e:#}"))?;
            let mut stored = fabric_engine::model_store::StoredModel::new(model.clone())
                .map_err(|e| format!("{e:#}"))?;
            fabric_engine::term_graph::folds::add_fold_tables(cx, &stored.model, &mut stored.graph)
                .map_err(|e| format!("{e:#}"))?;
            let mut by_placement: Vec<(String, Value)> = Vec::new();
            let mut checked = 0usize;
            for term in cx.ids().keys() {
                let class = cx.internal_class(term);
                let Some(bindings) = fabric_engine::build::services::class_bindings(cx, class)
                    .map_err(|e| format!("{e:#}"))?
                else {
                    continue;
                };
                let have = serde_json::to_value(&bindings).unwrap();
                let first = cx.class_terms(class)[0];
                let saved_fact: Value = serde_json::from_str(
                    stored
                        .graph
                        .term_fact(i64::from(first.0), "service_bindings")
                        .ok_or_else(|| format!("{name}: missing stored service_bindings for term {}", first.0))?,
                )
                .unwrap();
                assert_eq!(saved_fact, have);
                for placement in
                    fabric_engine::build::unit::placements_of(cx, &model, term, usize::MAX)
                        .map_err(|e| format!("{e:#}"))?
                {
                    by_placement.push((placement, have.clone()));
                    checked += 1;
                }
            }
            for (outer_path, outer_val) in &by_placement {
                for (inner_path, inner_val) in &by_placement {
                    if outer_path == inner_path {
                        continue;
                    }
                    let rel = if outer_path.is_empty() {
                        Some(inner_path.as_str())
                    } else {
                        inner_path
                            .strip_prefix(outer_path.as_str())
                            .and_then(|rest| rest.strip_prefix('/'))
                    };
                    if let Some(rel) = rel {
                        let want = under(outer_val, rel);
                        if &want != inner_val {
                            return Err(format!(
                                "{name}: at {inner_path} under {outer_path}: child {inner_val}, relativized {want}"
                            ));
                        }
                    }
                }
            }
            Ok(checked)
        })
        .unwrap();
        assert!(checked > 0, "{name}: no placement carries services");
    }
}

/// The flat bindings under `placement`, relative to it: the paths with the placement's own
/// segments taken off, the keys and the relation ends with its prefix taken off.
fn under(flat: &Value, placement: &str) -> Value {
    let depth = flat["paths"][placement].as_array().map_or(0, |p| p.len());
    let prefix = format!("{placement}/");
    let rel = |path: &str| -> Option<String> {
        if path == placement {
            Some(String::new())
        } else {
            path.strip_prefix(&prefix).map(str::to_owned)
        }
    };
    let mut paths = serde_json::Map::new();
    for (key, typed) in flat["paths"].as_object().unwrap() {
        if let Some(key) = rel(key) {
            let typed: Vec<Value> = typed.as_array().unwrap()[depth..].to_vec();
            paths.insert(key, Value::Array(typed));
        }
    }
    let mut parameters = serde_json::Map::new();
    for (key, value) in flat["parameters"].as_object().unwrap() {
        if let Some(key) = rel(key) {
            parameters.insert(key, value.clone());
        }
    }
    let end = |end: &Value| -> Value {
        let pair = end.as_array().unwrap();
        json!([rel(pair[0].as_str().unwrap()).unwrap(), pair[1]])
    };
    let mut relations = serde_json::Map::new();
    for (key, binding) in flat["relations"].as_object().unwrap() {
        if let Some(key) = rel(key) {
            relations.insert(
                key,
                json!({"from": end(&binding["from"]), "to": end(&binding["to"])}),
            );
        }
    }
    json!({"paths": paths, "parameters": parameters, "relations": relations})
}

/// The fold tables store each class's service bindings on its first term (RT-ARCH-1046): the
/// stored fact is the class value `class_bindings` produced, which the law above equates with the
/// flat bindings at every placement.
#[test]
fn the_fold_tables_store_the_service_bindings_of_each_class_per_term() {
    for name in ["c-layout-machine", "hdd-stream"] {
        let design = root().join(format!("examples/designs/{name}/design.v"));
        term_track::with_cx(&design, |cx| {
            let mut graph = fabric_engine::term_graph::TermGraphs::default();
            let model = fabric_engine::build::term_lower(cx).map_err(|e| format!("{e:#}"))?;
            fabric_engine::term_graph::folds::add_fold_tables(cx, &model, &mut graph)
                .map_err(|e| format!("{e:#}"))?;
            let mut expected = 0usize;
            for term in cx.ids().keys() {
                let class = cx.internal_class(term);
                if cx.class_terms(class)[0] != term {
                    continue;
                }
                let produced = fabric_engine::build::services::class_bindings(cx, class)
                    .map_err(|e| format!("{e:#}"))?;
                let stored = graph.term_fact(i64::from(term.0), "service_bindings");
                match (produced, stored) {
                    (Some(bindings), Some(text)) => {
                        let canonical =
                            serde_json::to_string(&serde_json::to_value(&bindings).unwrap())
                                .unwrap();
                        assert_eq!(text, canonical, "{name}: term {}", cx.ids().name(term));
                        expected += 1;
                    }
                    (None, None) => {}
                    (produced, stored) => panic!(
                        "{name}: term {}: produced {} stored {}",
                        cx.ids().name(term),
                        produced.is_some(),
                        stored.is_some()
                    ),
                }
            }
            assert!(expected > 0, "{name}: no class carries services");
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn portless_service_owners_share_checked_device_topologies() {
    use fabric_engine::{
        build::{expand::expand_rows, internal::topology_for_owners, services, term_lower},
        model_store,
    };
    let mut work = Vec::new();
    for (copies, wrapped, mixed) in [
        (4, false, false),
        (4, true, false),
        (8, false, false),
        (8, true, false),
        (4, true, true),
    ] {
        let fixture = tempfile::tempdir().unwrap();
        project(fixture.path());
        let design = fixture.path().join("design.v");
        let source = std::fs::read_to_string(&design).unwrap();
        let device = if wrapped { "holder" } else { "host" };
        let mut authored = source.replace(
                "module design; host host(); endmodule",
                &format!("module holder; host host(); endmodule\nmodule design; genvar i; for (i=0; i<{copies}; i=i+1) begin : bank {device} slot(); end endmodule"),
            );
        if mixed {
            let specs_path = fixture.path().join("devices.json");
            let mut catalog: Value =
                serde_json::from_slice(&fs::read(&specs_path).unwrap()).unwrap();
            catalog["components"]
                .as_array_mut()
                .unwrap()
                .push(component("fixture.plain", "computer", &[]));
            fs::write(&specs_path, catalog.to_string()).unwrap();
            let ending = authored.rfind("end endmodule").unwrap();
            authored.insert_str(ending + "end".len(), " plain another();");
            authored.push_str(
                r#"
(* rt_spec="fixture.plain" *) module plain;
  wire a;
  cpu cpu(.memory(a));
endmodule
"#,
            );
        }
        assert_ne!(source, authored);
        std::fs::write(&design, authored).unwrap();
        let independent = crate::phys::build(&design).unwrap();
        let topology = serde_json::to_value(&independent.fabric.internal_topology).unwrap();
        assert_eq!(
            topology["instances"].as_array().unwrap().len(),
            copies + usize::from(mixed)
        );
        term_track::with_cx(&design, |cx| {
            let model = term_lower(cx).unwrap();
            let root = cx.ids().root();
            let class = cx.internal_class(root);
            let checked = topology_for_owners(cx, class).unwrap();
            work.push(
                checked
                    .as_ref()
                    .map_or(0, |row| row.universe_subtree_visits),
            );
            assert_eq!(
                serde_json::to_value(expand_rows(&model).unwrap().internal_topology).unwrap(),
                topology
            );
            let bindings =
                serde_json::to_value(services::class_bindings(cx, class).unwrap()).unwrap();
            assert_eq!(bindings["relations"].as_object().unwrap().len(), copies);
            let mut graph = fabric_engine::term_graph::TermGraphs::default();
            fabric_engine::term_graph::folds::add_fold_tables(cx, &model, &mut graph).unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(
                    graph
                        .term_fact(i64::from(model.root.0), "service_bindings")
                        .unwrap()
                )
                .unwrap(),
                bindings
            );
            Ok(())
        })
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let built =
            model_store::physical::build_archive(&design, dir.path(), Default::default(), false)
                .unwrap();
        eprintln!(
            "RT1047 service archive copies={copies} wrapped={wrapped} mixed={mixed} sha={} model={}",
            built.seal.sha256, built.seal.model_id
        );
        drop(fixture);
        let (_, db) = model_store::physical::open_archive(dir.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            serde_json::to_value(expand_rows(&saved.model).unwrap().internal_topology).unwrap(),
            topology
        );
    }
    eprintln!("RT1047 service ordinary owner visits={work:?}");
    assert_eq!(
        work,
        vec![0; 5],
        "checked physical children own their device service relations"
    );
}

#[test]
fn portless_service_owners_keep_the_first_missing_peer() {
    let fixture = tempfile::tempdir().unwrap();
    project(fixture.path());
    let design = fixture.path().join("design.v");
    let source = std::fs::read_to_string(&design).unwrap();
    let authored = source.replace(
        "module design; host host(); endmodule",
        r#"
(* rt_spec="fixture.host" *) module bad_host;
 wire a,b,open_peer;
 cpu cpu(.memory(a)); memory memory(.dram(b));
 service link(.a(a),.b(open_peer));
endmodule
module holder; host host(); endmodule
module bad_holder; bad_host host(); endmodule
module design;
 holder first(); holder second(); bad_holder later();
endmodule
"#,
    );
    assert_ne!(source, authored);
    std::fs::write(&design, authored).unwrap();
    let bad_dir = tempfile::tempdir().unwrap();
    let actual = fabric_engine::model_store::physical::build_archive(
        &design,
        bad_dir.path(),
        Default::default(),
        false,
    )
    .err()
    .unwrap();
    let expected = "service relation endpoint must select exactly one real terminal (internal topology of bad_host)";
    assert_eq!(format!("{actual:#}"), expected);
    assert_eq!(term_track::term_error(&design).as_deref(), Some(expected));
}
