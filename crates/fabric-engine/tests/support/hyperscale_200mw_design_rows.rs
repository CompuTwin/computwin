//! The design rows of a full 200MW design by formula (RT-ARCH-814 steps 7m part C and 7z), shared by
//! `design_rows.rs` (the rows computed on their own) and the plain full-size tests of
//! `verilog_hyperscale_source.rs` (the rows of the production build).
//!
//! By formula: 8 rows of 22 compute racks, `NICS` planes. `NICS` domains of `rows x racks x 8`
//! members (a member is the NIC `p` of a compute tray), both reachability rows pass, every row is
//! composed. The islands per compute rack, from `libraries/devices/hyperscale_200mw.v`
//! (`rt_hs200_compute_rack`): the 8 computers (576 NVLink terminals each) and 8 NVLink switch
//! trays (576 ports each) are joined by 8 x 576 incidences, tray terminal `t*72 + v/8` of switch
//! tray `v % 8`, so switch tray `s` is joined to 72 terminals of every computer: it is one island
//! of its own, the 576 tray ports, the 8 x 72 computer terminals and the tray's crossbar (577 + 576
//! = 1,153 vertices), and a compute rack holds 8 of them; the computers' NIC ports are fabric
//! vertices outside every island. So the islands are `rows x racks x 8`, each switching, none with
//! a bridge. The structure original leaves the compute panel of every compute rack unplaced
//! (`rows x racks` devices), the other three designs place everything.
#![allow(dead_code)]

use fabric_analysis::check_summary as cs;
use fabric_engine::build::{graph_fabric::fabric_components, unit_graph::unit_parts, BuildCx};
use fabric_model::normalized::Model;

/// Every summary of the design `project` (`nics` planes, `rows x racks` compute racks of 8
/// trays, `unplaced` devices without a rack) is the formula's. `cx` and `model` are the term
/// model the summaries were decided on.
pub fn assert_full_200mw_rows(
    cx: &BuildCx<'_>,
    model: &Model,
    summaries: &cs::DesignSummaries,
    project: &str,
    (rows_n, racks, nics): (usize, usize, usize),
    unplaced: usize,
) {
    let trays = 8usize;
    let fc = fabric_components(cx).unwrap();
    let parts = unit_parts(cx, model)
        .unwrap()
        .expect("the islands are composed");
    let islands: u128 = parts
        .units
        .iter()
        .map(|u| u.placements * u.islands.len() as u128)
        .sum();
    assert_eq!(islands, (rows_n * racks * trays) as u128, "{project}");
    for island in parts.units.iter().flat_map(|u| &u.islands) {
        assert_eq!(island.vertices, 2 * 576 + 1, "{project}");
        assert!(island.switching && island.bridges.is_empty(), "{project}");
    }
    let members = rows_n * racks * 8;
    for reach in [&summaries.full_mesh, &summaries.fabric_only] {
        let cs::ReachabilityOutcome::Reachable(pass) = &reach.outcome else {
            panic!("{project}: the reachability row fails: {reach:?}");
        };
        assert_eq!(pass.assessed_total, nics, "{project}");
        assert!(
            pass.assessed_sample.iter().all(|d| d.count == members),
            "{project}"
        );
        assert_eq!(pass.alone_total, 0, "{project}");
    }
    let components = match &summaries.partitions {
        cs::PartitionSummary::Mismatch {
            num_components,
            components_without_endpoints_or_switches,
            ..
        } => {
            assert_eq!(*components_without_endpoints_or_switches, 0, "{project}");
            *num_components
        }
        other => panic!("{project}: the partitions row is {other:?}"),
    };
    assert_eq!(
        components as u128,
        fc.components.len() as u128 + fc.lone_members() + islands,
        "{project}"
    );
    let cs::DegreeSummary::Tiers { non_uniform } = &summaries.degree else {
        panic!("{project}: the degree row: {:?}", summaries.degree);
    };
    assert!(non_uniform.is_empty(), "{project}: {non_uniform:?}");
    assert_eq!(summaries.placement.unplaced_total, unplaced, "{project}");
    assert_eq!(
        summaries.placement.unplaced_sample.len(),
        unplaced.min(cs::PLACEMENT_DETAIL_SAMPLE),
        "{project}"
    );
    for device in &summaries.placement.unplaced_sample {
        assert!(
            device.path.ends_with("/unit/panel"),
            "{project}: {}",
            device.path
        );
        assert!(
            device
                .rack
                .as_deref()
                .is_some_and(|r| device.path.starts_with(r)),
            "{project}: {device:?}"
        );
    }
    eprintln!(
        "design_rows {project}: {} fabric components, {islands} islands, {components} components, {unplaced} unplaced",
        fc.components.len()
    );
}
