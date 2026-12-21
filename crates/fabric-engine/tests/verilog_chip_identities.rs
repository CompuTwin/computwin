#![cfg(feature = "verilog")]
//! RT-ARCH-121: socket, package, die and NUMA domain are distinct typed identities with
//! no assumed one-to-one correspondence. One socket holds one package with two dies, and
//! two configured NUMA domains share that socket.
use fabric_model::internal_topology::ComponentKind as K;
use serde_json::{json, Value};
use std::fs;

const DESIGN: &str = r#"
(* blackbox, rt_spec = "t.core.v1" *) module t_core; endmodule
(* blackbox, rt_spec = "t.nic.v1" *) module t_nic(inout wire uplink); endmodule
(* rt_spec = "t.die.v1" *)
module t_die;
    genvar c;
    generate for (c = 0; c < 2; c = c + 1) begin: cores
        t_core core();
    end endgenerate
endmodule
(* rt_spec = "t.package.v1" *)
module t_package;
    genvar d;
    generate for (d = 0; d < 2; d = d + 1) begin: dies
        t_die die();
    end endgenerate
endmodule
(* rt_spec = "t.socket.v1" *)
module t_socket; t_package cpu(); endmodule
(* rt_spec = "t.host.v1" *)
module t_host(inout wire uplink);
    t_socket socket();
    t_nic nic(.uplink(uplink));
endmodule
module design;
    wire fabric;
    t_host host(.uplink(fabric));
endmodule
"#;

fn source() -> &'static str {
    "Authored RT-ARCH-121 fixture, not a vendor product"
}

fn core_path(die: usize, core: usize) -> Value {
    json!([
        "socket",
        "cpu",
        format!("dies[{die}]"),
        "die",
        format!("cores[{core}]"),
        "core"
    ])
}

fn specifications() -> Value {
    let component = |id: &str, kind: &str| {
        json!({"id":id,"revision":"1","kind":kind,
            "source":{"title":source(),"reference":"fixture:rt121","revision":"1"}})
    };
    let mut die = component("t.die.v1", "die");
    die["containment"] = json!({"allowed_children":["core"],"allowed_parents":["cpu_package"]});
    die["facts"] = json!({"core_count":{"value":{"literal":2},"unit":"count"}});
    die["inventory_complete"] = json!(true);
    let mut package = component("t.package.v1", "cpu_package");
    package["containment"] = json!({"allowed_children":["die"],"allowed_parents":["socket"]});
    let mut socket = component("t.socket.v1", "socket");
    socket["containment"] =
        json!({"allowed_children":["cpu_package"],"allowed_parents":["computer"]});
    let eth = json!([{"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000_u64},"lanes":{"literal":1}}]);
    let mut nic = component("t.nic.v1", "nic_controller");
    nic["interfaces"] = json!({"uplink":{"direction":"inout","granularity":"link",
        "binding":{"kind":"fixed","terminals":["nic0"]}}});
    nic["terminals"] = json!([{"id":"nic0","modes":["eth100"],"connector":"LcDuplex"}]);
    nic["modes"] = eth.clone();
    let mut host = component("t.host.v1", "computer");
    host["interfaces"] = nic["interfaces"].clone();
    host["terminals"] = json!([{"id":"nic0","modes":["eth100"],"connector":"LcDuplex",
        "logical_index":0,"export":{"instance":["nic"],"interface":"uplink","bit":0}}]);
    host["modes"] = eth;
    host["facts"] = json!({"rack_units":{"value":{"literal":1},"unit":"rack_units"}});
    host["numa"] = json!({
        "sockets":[{"id":"s0","path":["socket"]}],
        "domains":[
            {"id":"d0","socket_id":"s0","cpu":[{"path":core_path(0,0)},{"path":core_path(0,1)}]},
            {"id":"d1","socket_id":"s0","cpu":[{"path":core_path(1,0)},{"path":core_path(1,1)}]}
        ]
    });
    json!({"format":"computwin.specifications.v1","components":[
        component("t.core.v1", "core"), nic, die, package, socket, host]})
}

fn project(change: impl FnOnce(&mut Value, &mut String)) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut specs = specifications();
    let mut design = DESIGN.to_owned();
    change(&mut specs, &mut design);
    fs::write(dir.path().join("design.v"), design).unwrap();
    fs::write(
        dir.path().join("specifications.json"),
        serde_json::to_vec(&specs).unwrap(),
    )
    .unwrap();
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&json!({"format":"computwin.design.v1","top":"design",
            "sources":["design.v"],
            "specifications":["specifications.json"]}))
        .unwrap(),
    )
    .unwrap();
    dir
}

fn compile(dir: &tempfile::TempDir) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    crate::phys::build(&dir.path().join("design.v"))
}

#[test]
fn one_socket_two_dies_and_two_numa_domains_remain_distinct_identities() {
    let dir = project(|_, _| {});
    let design = compile(&dir).unwrap_or_else(|e| panic!("{e:#}"));
    let internal = design.fabric.internal_topology.as_ref().unwrap();
    let host = internal
        .instances
        .iter()
        .find(|i| i.owner_path == "host")
        .expect("computer internal topology");
    let components: std::collections::BTreeMap<_, _> = host
        .topology
        .components
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    assert_eq!(components["socket"].kind, K::Socket);
    assert_eq!(components["socket/cpu"].kind, K::CpuPackage);
    assert_eq!(
        components["socket/cpu"].parent_component.as_deref(),
        Some("socket")
    );
    for die in 0..2 {
        let path = format!("socket/cpu/dies[{die}]/die");
        assert_eq!(components[path.as_str()].kind, K::Die);
        assert_eq!(
            components[path.as_str()].parent_component.as_deref(),
            Some("socket/cpu"),
            "both dies belong to the one package"
        );
        for core in 0..2 {
            let core = format!("{path}/cores[{core}]/core");
            assert_eq!(components[core.as_str()].kind, K::Core);
            assert_eq!(
                components[core.as_str()].parent_component.as_deref(),
                Some(path.as_str())
            );
        }
    }
    assert_eq!(
        components.values().filter(|c| c.kind == K::Socket).count(),
        1
    );
    assert_eq!(
        components
            .values()
            .filter(|c| c.kind == K::CpuPackage)
            .count(),
        1
    );
    assert_eq!(components.values().filter(|c| c.kind == K::Die).count(), 2);
    let numa = host.topology.configured_numa.as_ref().unwrap();
    assert_eq!(numa.domains.len(), 2, "two domains on one socket");
    for (index, domain) in numa.domains.iter().enumerate() {
        assert_eq!(domain.id, format!("d{index}"));
        assert_eq!(domain.socket_component.as_deref(), Some("socket"));
        assert_eq!(
            domain.cpu_components,
            (0..2)
                .map(|c| format!("socket/cpu/dies[{index}]/die/cores[{c}]/core"))
                .collect::<Vec<_>>()
        );
    }
    let nic = components["nic"];
    assert_eq!(nic.kind, K::NicController);
}

#[test]
fn die_outside_a_package_and_shared_numa_membership_reject() {
    // A die placed directly in a socket is not silently treated as its package.
    let dir = project(|_, design| {
        *design = design.replace(
            "module t_socket; t_package cpu(); endmodule",
            "module t_socket; t_die cpu(); endmodule",
        );
    });
    let error = format!(
        "{:#}",
        compile(&dir).err().expect("die cannot replace package")
    );
    assert!(error.contains("cannot physically contain"), "{error}");
    // One core cannot belong to both domains of the shared socket.
    let dir = project(|specs, _| {
        specs["components"][5]["numa"]["domains"][1]["cpu"][0]["path"] = core_path(0, 0);
    });
    let error = format!("{:#}", compile(&dir).err().expect("duplicate membership"));
    assert!(error.contains("duplicate membership"), "{error}");
}
