#![cfg(feature = "verilog")]

//! Engine-owned end-to-end pipeline tests: native design → GraphIR → analysis → reconcile.
//!
//! The native designs are built from their example projects and checked by analysis, not against a
//! saved expansion (RT-ARCH-809): the wiring and the graph cardinalities are written as formulas of
//! each design's own parameters (`support/fam5_topologies.rs`), the graph is checked against the
//! model's cables (`support/fam5_graph.rs`), and every check is shown to reject deliberately wrong
//! designs.
//!
//! Exercises the entire pipeline on real example topologies to catch integration issues between
//! crates.

#[path = "support/fam5_graph.rs"]
mod fam5_graph;
#[path = "support/fam5_topologies.rs"]
mod fam5_topologies;

use fabric_analysis::{bfs_reachable, cable_bridges, CableGraph};
use fabric_model::FabricDef;
use fam5_graph as g;
use fam5_graph::Cable;
use fam5_topologies::*;

/// Cable bridges of the lowered graph: cables whose loss disconnects the fabric.
fn bridge_count(f: &FabricDef) -> usize {
    let lowered = g::lower(f).unwrap();
    cable_bridges(&CableGraph::new(&lowered.graph).expect("typed cable evidence")).len()
}

/// Full pipeline on the folded Clos: build → graph → reachability → bridges → reconcile.
#[test]
fn e2e_clos_intent_full_pipeline() {
    let fabric = g::compile("examples/designs/clos");
    let spec = clos_spec();
    let (h, pods) = (spec.k / 2, spec.pods);
    let expected = spec.expected();

    // Stage 1: graph build. Cardinality is a formula of K and PODS: pods * H edge and aggregation
    // switches, H * H cores, 2 * pods * H * H cables.
    assert_eq!(fabric.switches.len(), 2 * pods * h + h * h);
    assert_eq!(fabric.connections.len(), 2 * pods * h * h);
    assert_eq!(expected.violations(&fabric), Vec::<String>::new());
    let lowered = g::lower(&fabric).unwrap();
    let graph = &lowered.graph;
    assert!(graph.num_vertices() > 0 && graph.num_edges() > 0);

    // Stage 2: reachability. Every edge switch reaches every other edge switch (from the
    // switches' unwired ports), and a Clos is one connected fabric.
    let free = |e: usize, p: usize| format!("pods[{p}]/edges[{e}]/edge/p{}", spec.switch_ports - 1);
    let start = graph.vertex_by_path(&free(0, 0)).unwrap().index();
    let reach = bfs_reachable(graph, start);
    for p in 0..pods {
        for e in 0..h {
            let v = graph.vertex_by_path(&free(e, p)).unwrap().index();
            assert!(reach.is_reachable(v), "edge switch {p}/{e} unreachable");
        }
    }
    assert_eq!(g::graph_port_partition(&fabric, graph).len(), 1);

    // Stage 3: bridge analysis. With H >= 2 every cable has an alternative path, so none is a
    // bridge; with one edge uplink removed the remaining uplink is.
    assert!(h >= 2);
    assert_eq!(bridge_count(&fabric), 0);
    let mut cut = fabric.clone();
    let dropped = format!("pods[0]/edges[0]/edge/p{}", spec.uplink_base + 1);
    cut.connections
        .retain(|c| c.src_path != dropped && c.dst_path != dropped);
    assert_eq!(cut.connections.len() + 1, fabric.connections.len());
    assert!(bridge_count(&cut) > 0, "a lone uplink is a bridge");

    // Stage 4: zero-drift reconciliation of a greenfield design: every cable matches.
    let (diffs, matched) = g::drift(&fabric).unwrap();
    assert_eq!(diffs, 0, "greenfield Clos should have zero drift");
    assert_eq!(matched, fabric.connections.len());

    // Deliberately wrong Clos designs are rejected by the same analysis.
    let mutations = g::standard_mutations();
    g::assert_rejects(&fabric, &|m| expected.violations(m), &g::refs(&mutations));
    g::assert_rejects(
        &fabric,
        &|m| expected.violations(m),
        &[("a cable moved to another port", &g::moved_port)],
    );
}

/// Full pipeline on the larger public training-cluster fixture.
#[test]
fn e2e_complex_training_full_pipeline() {
    let fabric = g::compile("examples/designs/onboarding-ai-training");
    let spec = complex_training_spec();
    assert_eq!(spec.violations(&fabric), Vec::<String>::new());
    let lowered = g::lower(&fabric).unwrap();
    assert!(
        lowered.graph.num_vertices() > 100,
        "complex training fixture should have many vertices"
    );

    // Reachability: from one computer's port, the same fabric plane reaches exactly one port of
    // every computer; the other planes are separate fabrics.
    assert_eq!(g::reachable_compute_ports(&fabric), spec.computes);

    // Zero drift: every cable matches.
    let (diffs, matched) = g::drift(&fabric).unwrap();
    assert_eq!(diffs, 0, "complex training greenfield: {diffs} diffs");
    assert_eq!(matched, fabric.connections.len());

    let mutations = tiered_mutations();
    g::assert_rejects(&fabric, &|m| spec.violations(m), &g::refs(&mutations));
}

/// Full pipeline on the multi-plane source Clos.
#[test]
fn e2e_structure_clos_full_pipeline() {
    let fabric = g::compile("examples/designs/clos-source");
    let spec = clos_source_spec();
    assert_eq!(spec.violations(&fabric), Vec::<String>::new());

    // Reachability: a multi-plane Clos is one fabric per plane. From a computer's NIC, exactly the
    // same plane's NIC of every computer is reachable: 1 / planes of all compute ports.
    let ports = fabric.computes.len() * spec.compute_ports;
    let reachable = g::reachable_compute_ports(&fabric);
    assert_eq!(reachable, spec.computes);
    assert_eq!(reachable * spec.planes, ports);

    let (diffs, matched) = g::drift(&fabric).unwrap();
    assert_eq!(diffs, 0);
    assert_eq!(matched, fabric.connections.len());

    let mutations = tiered_mutations();
    g::assert_rejects(&fabric, &|m| spec.violations(m), &g::refs(&mutations));
}

/// RT-ARCH-010: exact GraphIR cardinality and mate-key identity, one design per family. Every
/// count is a formula of the family's parameters (torus: `D * N` cables for `N` nodes in `D`
/// dimensions, so `2 * D * N` cable ends; hypercube: `n * 2^(n-1)` cables; dragonfly: local mesh,
/// global pairs and endpoint attachments; Clos: `2 * pods * (K/2)^2`; InfiniBand: per-tier stripes)
/// and mate keys must pair connectors one to one. A wrong cable, port, length or lane count changes
/// a count, a distance or the wiring and fails here.
#[test]
fn family_graph_cardinalities_follow_topology_parameters() {
    let mutations = g::standard_mutations();
    let standard = g::refs(&mutations);
    let moved: (&str, &dyn Fn(&mut FabricDef)) = ("a cable moved to another port", &g::moved_port);

    // Clos.
    let clos = g::compile("examples/designs/clos");
    let spec = clos_spec();
    let expected = spec.expected();
    assert_eq!(
        clos.connections.len(),
        2 * spec.pods * (spec.k / 2) * (spec.k / 2)
    );
    g::assert_rejects(
        &clos,
        &|m| expected.violations(m),
        &[standard.as_slice(), &[moved]].concat(),
    );

    // InfiniBand: the spec's tier formulas; cables are 3 * ROWS * 2 rails * 64 stripes.
    let ib = g::compile("examples/designs/ib-cluster-256");
    let spec = ib_spec();
    assert_eq!(ib.connections.len(), 3 * 4 * 2 * 64);
    let mutations = tiered_mutations();
    g::assert_rejects(&ib, &|m| spec.violations(m), &g::refs(&mutations));

    // Dragonfly.
    let df = g::compile("examples/designs/dragonfly");
    let p = design_parameters("examples/designs/dragonfly");
    let (groups, routers, per_pair) = (
        p["GROUPS"] as usize,
        p["ROUTERS"] as usize,
        p["LINKS_PER_PAIR"] as usize,
    );
    let spec = Dragonfly {
        groups,
        routers,
        links_per_pair: per_pair,
        global_ports: p["GLOBAL_PORTS_PER_ROUTER"] as usize,
        endpoints: p["ENDPOINTS_PER_GROUP"] as usize,
        switch_ports: 16,
        local: Cable {
            length_mm: 2000,
            positions: 2,
        },
        global: Cable {
            length_mm: 10000,
            positions: 2,
        },
        endpoint: Cable {
            length_mm: 2000,
            positions: 2,
        },
    };
    let local = groups * routers * (routers - 1) / 2;
    let global = groups * (groups - 1) / 2 * per_pair;
    assert_eq!(
        df.connections.len(),
        local + global + groups * spec.endpoints
    );
    let expected = spec.expected();
    g::assert_rejects(
        &df,
        &|m| expected.violations(m),
        &[standard.as_slice(), &[moved]].concat(),
    );

    // Torus: the reference 4 x 4 fixture with a computer on every node, and the 3 x 2 example.
    let torus = g::compile("tests/fixtures/verilog/ref-torus-4x4");
    let spec = Torus {
        dims: vec![4, 4],
        port_base: 12,
        switch_ports: 16,
        link: Cable {
            length_mm: 2000,
            positions: 8,
        },
        switch: Box::new(|n| {
            format!(
                "DC/HALL/rows[{}]/row/nodes[{}]/SWITCH_RACK_0/torus_sw",
                n / 4,
                n % 4
            )
        }),
        computer: Some((
            Box::new(|n| format!("DC/HALL/rows[{}]/row/nodes[{}]/RACK_0/node0", n / 4, n % 4)),
            Cable {
                length_mm: 1000,
                positions: 8,
            },
        )),
    };
    // D * N torus cables plus N attachments.
    assert_eq!(
        torus.connections.len(),
        spec.dims.len() * spec.nodes() + spec.nodes()
    );
    let expected = spec.expected();
    g::assert_rejects(
        &torus,
        &|m| expected.violations(m),
        &[standard.as_slice(), &[moved]].concat(),
    );

    let p = design_parameters("examples/designs/torus");
    let dims = vec![p["X"] as usize, p["Y"] as usize];
    let example = g::compile("examples/designs/torus");
    let spec = Torus {
        dims,
        port_base: 0,
        switch_ports: 16,
        link: Cable {
            length_mm: 2000,
            positions: 2,
        },
        switch: Box::new(|n| format!("routers[{n}]/router")),
        computer: None,
    };
    assert_eq!(example.connections.len(), spec.dims.len() * spec.nodes());
    let expected = spec.expected();
    g::assert_rejects(
        &example,
        &|m| expected.violations(m),
        &[standard.as_slice(), &[moved]].concat(),
    );

    // Hypercube: n * 2^(n-1) cables.
    let cube = g::compile("examples/designs/hypercube");
    let n = design_parameters("examples/designs/hypercube")["DIMENSIONS"] as usize;
    assert_eq!(cube.connections.len(), n * (1usize << (n - 1)));
    let spec = Hypercube {
        dimensions: n,
        switch_ports: 16,
        link: Cable {
            length_mm: 2000,
            positions: 2,
        },
        switch: Box::new(|v| format!("nodes[{v}]/router")),
    };
    let expected = spec.expected();
    g::assert_rejects(
        &cube,
        &|m| expected.violations(m),
        &[standard.as_slice(), &[moved]].concat(),
    );
}
