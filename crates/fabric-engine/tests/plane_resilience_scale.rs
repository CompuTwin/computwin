#![cfg(feature = "verilog")]
//! RT-ARCH-742 slice B: timing of the single-failure pass on a hyperscale model. Ignored by
//! default; run it on the cluster (it elaborates the 200 MW hyperscale design):
//!
//! ```text
//! cargo test -p fabric-engine --release --test integration_7 \
//!     plane_resilience_scale -- --ignored --nocapture
//! ```
//!
//! It compiles `examples/designs/hyperscale-200mw` with one plane per reachability domain
//! (`plane0`, `plane1`, ...) under a contract, then times `analyze_contracts` alone (planes,
//! sharing, per-plane connectivity and every single switch, cable and lane failure) and prints the
//! element counts. The pass must be linear in switches plus links per plane: compare the time with
//! the sizes printed, and read `recomputed_elements` from the record: zero means no element needed
//! a recomputation (a multi-homed endpoint or a shared element would show there).
use fabric_engine::verilog_isolation::{analyze_contracts, ClosureRule};
use fabric_verilog::identity::escape;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

const CONTRACT: &str = "
create_plane rail0
create_plane rail1
current_block design {
    set_property RT_PLANE_FROM_DOMAIN [get_domains {DC/HALL:plane0}] [get_planes rail0]
    set_property RT_PLANE_FROM_DOMAIN [get_domains {DC/HALL:plane1}] [get_planes rail1]
}
set c [create_contract hyperscale]
set_property RT_CONTRACT_PLANES [get_planes -glob {rail*}] $c
set_property RT_CONTRACT_MIN_PLANES 1 $c
set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c
set_property RT_CONTRACT_SEVERITY warning $c
";

#[test]
#[ignore = "cluster scale run: elaborates the hyperscale design"]
fn plane_resilience_scale_times_the_single_failure_pass() {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/hyperscale-200mw");
    let dir = tempfile::tempdir().unwrap();
    for file in ["design.v", "constraints.tcl"] {
        std::fs::copy(source.join(file), dir.path().join(file)).unwrap();
    }
    std::fs::write(dir.path().join("constraints-contract.tcl"), CONTRACT).unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    // Manifest paths must be relative and stay inside the project, so copy every source and
    // specification beside the copied design under a flat name (as verilog_hyperscale_source
    // does).
    for key in ["sources", "specifications"] {
        let list = manifest[key].as_array_mut().unwrap();
        for (index, entry) in list.iter_mut().enumerate() {
            let relative = entry.as_str().unwrap().to_owned();
            if relative == "design.v" {
                continue;
            }
            let path = source.join(&relative);
            let name = format!(
                "{key}{index}_{}",
                path.file_name().unwrap().to_str().unwrap()
            );
            std::fs::copy(&path, dir.path().join(&name)).unwrap();
            *entry = serde_json::json!(name);
        }
    }
    manifest["constraints"] = serde_json::json!(["constraints.tcl", "constraints-contract.tcl"]);
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    let compiled = crate::phys::build(&dir.path().join("design.json")).unwrap();
    let constraints = compiled.stored.constraint_declarations().unwrap().unwrap();
    // The stock two-plane project contains eight computers in each of 22 racks across eight
    // rows. Each scoped domain selects one distinct physical port on every one of those hosts.
    let computers = compiled.fabric.computes.iter().chain(
        compiled
            .fabric
            .groups
            .iter()
            .flat_map(|group| &group.computes),
    );
    let owners: BTreeMap<_, _> = computers
        .flat_map(|host| {
            host.ports
                .iter()
                .map(|port| (port.path.as_str(), host.path.as_str()))
        })
        .collect();
    let all_hosts: BTreeSet<_> = owners.values().copied().collect();
    assert_eq!(all_hosts.len(), 8 * 22 * 8);
    for plane in 0..2 {
        let name = format!("domain:{}", escape(&format!("DC/HALL:plane{plane}")));
        let terminals = &compiled.fabric.required_reachability_domains[&name];
        assert_eq!(terminals.len(), all_hosts.len());
        let selected: BTreeSet<_> = terminals.iter().map(|port| owners[port.as_str()]).collect();
        assert_eq!(selected, all_hosts);
    }
    let start = Instant::now();
    let analyses = analyze_contracts(
        &compiled.components,
        &constraints,
        &compiled.fabric,
        ClosureRule::Claim,
    )
    .unwrap();
    let elapsed = start.elapsed();
    assert_eq!(analyses.len(), 1);
    let record = &analyses[0].record;
    assert_eq!(record.planes, ["rail0", "rail1"]);
    assert_eq!(record.endpoints, 1_408);
    assert_eq!(record.pairs, 990_528);
    assert_eq!(record.cuts.len(), 96);
    assert_eq!(record.endpoint_local_cuts, 8_448);
    assert_eq!(record.recomputed_elements, 0);
    println!(
        "single-failure pass: {:.3}s for {} switches, {} links, {} judged endpoints, {} pairs, \
         {} classes; {} cuts, {} endpoint-local, {} recomputed",
        elapsed.as_secs_f64(),
        compiled.fabric.switches.len(),
        compiled.fabric.connections.len(),
        record.endpoints,
        record.pairs,
        record.classes,
        record.cuts.len(),
        record.endpoint_local_cuts,
        record.recomputed_elements
    );
}
