//! Engine-owned scaling benchmark for the GraphIR construction hot path.
//!
//! Benches `lower_fabric_to_graph` + `GraphBuilder::finish()` — the streaming
//! CSR construction that turns a `FabricDef` into the on-disk memory-mapped graph.
//! docs/TODO.md explicitly flags "Improve graph-build memory usage for very
//! large fabrics", so this bench also records a memory metric: peak resident
//! set size (RSS, via getrusage `ru_maxrss`) delta across the build, and the
//! size of the on-disk graph directory it produces.
//!
//! Scales (CLOS link count):
//!   - small:  ~1k links
//!   - medium: ~16k links
//!   - large:  ~130k links (gated behind COMPUTWIN_BENCH_LARGE=1)
//!
//! The memory numbers are printed to stderr at startup for each scale (run
//! `cargo bench -p fabric-engine --bench graph_build` and read the
//! `[graph_build:...]` lines); criterion tracks the wall-time regression.

use std::time::Duration;

use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};
use fabric_graph::builder::GraphMetadata;
use fabric_graph::{EdgeSink, GraphBuilder, TopologyMetadata};
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, FabricDef, GraphHierarchyNodeDef, PortDef,
    PortDirection, SwitchDef,
};

struct ClosParams {
    num_leaves: usize,
    num_spines: usize,
    ports_per_leaf: usize,
    ports_per_spine: usize,
    endpoints_per_leaf: usize,
}

fn build_clos_fabric_def(p: &ClosParams) -> FabricDef {
    let mut fabric = FabricDef::new("bench-clos");

    let mut spines = Vec::with_capacity(p.num_spines);
    for si in 0..p.num_spines {
        let path = format!("spine-{si}");
        let ports: Vec<PortDef> = (0..p.ports_per_spine as u32)
            .map(|i| PortDef {
                index: i,
                path: format!("{path}.p{i}"),
                direction: PortDirection::Down,
            })
            .collect();
        let sw = SwitchDef {
            name: path.clone(),
            path: path.clone(),
            tier: "spine".to_string(),
            num_ports: p.ports_per_spine as u32,
            populated_ports: None,
            ports,
            location: None,
            position_3d: None,
            part: None,
            height_u: None,
        };
        spines.push(sw.clone());
        fabric.add_switch(sw);
    }

    let mut leaves = Vec::with_capacity(p.num_leaves);
    for li in 0..p.num_leaves {
        let path = format!("leaf-{li}");
        let ports: Vec<PortDef> = (0..p.ports_per_leaf as u32)
            .map(|i| PortDef {
                index: i,
                path: format!("{path}.p{i}"),
                direction: if (i as usize) < p.num_spines {
                    PortDirection::Up
                } else {
                    PortDirection::Down
                },
            })
            .collect();
        let sw = SwitchDef {
            name: path.clone(),
            path: path.clone(),
            tier: "leaf".to_string(),
            num_ports: p.ports_per_leaf as u32,
            populated_ports: None,
            ports,
            location: None,
            position_3d: None,
            part: None,
            height_u: None,
        };
        leaves.push(sw.clone());
        fabric.add_switch(sw);
    }

    let mut computes = Vec::new();
    for li in 0..p.num_leaves {
        for ei in 0..p.endpoints_per_leaf {
            let path = format!("compute-{li}-{ei}");
            let ports = vec![PortDef {
                index: 0,
                path: format!("{path}.nic0"),
                direction: PortDirection::Up,
            }];
            let comp = ComputeDef {
                name: path.clone(),
                path: path.clone(),
                num_nics: 1,
                ports,
                num_nvlink_ports: 0,
                nvlink_ports: Vec::new(),
                location: None,
                position_3d: None,
                part: None,
                height_u: None,
            };
            computes.push((li, ei, comp.clone()));
            fabric.add_compute(comp);
        }
    }

    for (li, ei, comp) in &computes {
        let leaf = &leaves[*li];
        let leaf_port_idx = p.num_spines + *ei;
        fabric.add_connection(ConnectionDef {
            src_path: comp.ports[0].path.clone(),
            dst_path: leaf.ports[leaf_port_idx].path.clone(),
            positions: 1,
            length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
        });
    }

    for (li, leaf) in leaves.iter().enumerate() {
        for (si, spine) in spines.iter().enumerate() {
            fabric.add_connection(ConnectionDef {
                src_path: leaf.ports[si].path.clone(),
                dst_path: spine.ports[li].path.clone(),
                positions: 1,
                length_nm: Some(fabric_model::Length::from_cm(500).unwrap()),
                length_unknown: None,
                cable_name: None,
                segment_cable_ids: Vec::new(),
                bundle_name: None,
                medium: CableMedium::Fiber,
                mate_key: None,
                polarity: None,
            });
        }
    }

    install_benchmark_hierarchy(&mut fabric);
    fabric
}

fn install_benchmark_hierarchy(fabric: &mut FabricDef) {
    use fabric_model::schema::NodeKind;

    let root = "graph-build-benchmark-root".to_string();
    let mut hierarchy = vec![GraphHierarchyNodeDef {
        local_id: root.clone(),
        path: root.clone(),
        parent_path: None,
        kind: NodeKind::Datacenter,
        logical_plane_ordinal: None,
        sibling_order: 0,
        traversal_order: 0,
    }];
    for (index, (path, kind)) in fabric
        .switches
        .iter()
        .map(|switch| (switch.path.as_str(), NodeKind::Switch))
        .chain(
            fabric
                .computes
                .iter()
                .map(|compute| (compute.path.as_str(), NodeKind::Compute)),
        )
        .enumerate()
    {
        let order = u32::try_from(index + 1).expect("benchmark hierarchy fits u32");
        hierarchy.push(GraphHierarchyNodeDef {
            local_id: path.to_string(),
            path: path.to_string(),
            parent_path: Some(root.clone()),
            kind,
            logical_plane_ordinal: None,
            sibling_order: order - 1,
            traversal_order: order,
        });
    }
    fabric.graph_hierarchy = hierarchy;
}

fn params_for(label: &str) -> ClosParams {
    match label {
        "small" => ClosParams {
            num_leaves: 8,
            num_spines: 4,
            ports_per_leaf: 64,
            ports_per_spine: 64,
            endpoints_per_leaf: 32,
        },
        "medium" => ClosParams {
            num_leaves: 32,
            num_spines: 16,
            ports_per_leaf: 64,
            ports_per_spine: 64,
            endpoints_per_leaf: 48,
        },
        "large" => ClosParams {
            num_leaves: 256,
            num_spines: 32,
            ports_per_leaf: 512,
            ports_per_spine: 256,
            endpoints_per_leaf: 480,
        },
        other => panic!("unknown scale {other}"),
    }
}

/// Peak resident set size in KiB (Linux) / bytes (macOS), from getrusage.
fn peak_rss_kib() -> i64 {
    #[cfg(unix)]
    {
        // SAFETY: getrusage with a zeroed rusage struct is sound.
        unsafe {
            let mut usage: libc::rusage = std::mem::zeroed();
            if libc::getrusage(libc::RUSAGE_SELF, &mut usage) == 0 {
                // Linux reports KiB; macOS reports bytes. Normalize to KiB.
                #[cfg(target_os = "macos")]
                {
                    return usage.ru_maxrss / 1024;
                }
                #[cfg(not(target_os = "macos"))]
                {
                    return usage.ru_maxrss;
                }
            }
        }
    }
    -1
}

fn dir_size_bytes(path: &std::path::Path) -> u64 {
    let mut total = 0;
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                total += dir_size_bytes(&p);
            } else if let Ok(md) = p.metadata() {
                total += md.len();
            }
        }
    }
    total
}

fn build_graph(fabric: &FabricDef, dir: &std::path::Path) -> GraphMetadata {
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric)
        .expect("benchmark fabric must have representable GraphIR cardinality");
    let metadata = TopologyMetadata {
        name: fabric.name.clone(),
        num_vertices: cardinality.num_vertices,
        estimated_edges: cardinality.num_edges,
    };
    let mut builder =
        GraphBuilder::new_with_exact_lowering_capacity(dir, metadata, cardinality.num_cables)
            .unwrap();
    fabric_engine::lower_fabric_to_graph(
        fabric,
        fabric_graph::ReachabilityScopeContract::Global,
        &mut builder,
    )
    .unwrap();
    builder.finish().unwrap()
}

fn bench_graph_build(c: &mut Criterion) {
    let large = std::env::var("COMPUTWIN_BENCH_LARGE").is_ok();
    let mut scales = vec!["small", "medium"];
    if large {
        scales.push("large");
    }

    let mut group = c.benchmark_group("graph_build");
    group.sample_size(15);
    group.measurement_time(Duration::from_secs(8));

    for label in scales {
        let fabric = build_clos_fabric_def(&params_for(label));
        let links = fabric.connections.len() as u64;

        // One-shot memory + size measurement (printed, not part of criterion's
        // timing): peak RSS delta across a single build, and on-disk graph size.
        let rss_before = peak_rss_kib();
        let tmp = tempfile::TempDir::new().unwrap();
        let meta = build_graph(&fabric, tmp.path());
        let rss_after = peak_rss_kib();
        let disk = dir_size_bytes(tmp.path());
        let csr_clone_avoided =
            meta.num_directed_edges * std::mem::size_of::<(u32, u32, u32)>() as u64;
        eprintln!(
            "[graph_build:{label}] connections={links} graph_vertices={} graph_edges={} \
             peak_rss_before={rss_before}KiB peak_rss_after={rss_after}KiB \
             peak_rss_delta={}KiB on_disk={} bytes ({:.1} MiB) \
             csr_buffer_clone_avoided={} bytes ({:.1} MiB)",
            meta.num_vertices,
            meta.num_edges,
            rss_after.saturating_sub(rss_before),
            disk,
            disk as f64 / (1024.0 * 1024.0),
            csr_clone_avoided,
            csr_clone_avoided as f64 / (1024.0 * 1024.0),
        );
        drop(tmp);

        group.throughput(Throughput::Elements(links));
        group.bench_with_input(
            BenchmarkId::new("lower_fabric_to_graph", label),
            &fabric,
            |b, fabric| {
                b.iter_batched(
                    || tempfile::TempDir::new().unwrap(),
                    |dir| {
                        let m = build_graph(black_box(fabric), dir.path());
                        black_box(m)
                    },
                    criterion::BatchSize::PerIteration,
                );
            },
        );
    }

    group.finish();
}

criterion_group!(benches, bench_graph_build);
criterion_main!(benches);
