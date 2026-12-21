//! GraphIR holds cable membership by registry ordinal. A verified companion
//! model can supply the ordered traversal of each selected lane.

use fabric_analysis::trace::FiberTraceSegment;
use fabric_engine::build::routes::PanelWires;
use fabric_engine::model_store::{self, Seal};
use fabric_graph::{EdgeId, EdgeRelation};
use std::collections::BTreeMap;
use std::path::Path;

pub(crate) fn traversal_orders(
    dir: &Path,
    segments: &[FiberTraceSegment],
) -> BTreeMap<EdgeId, Vec<String>> {
    let requested = || {
        segments.iter().filter(|segment| {
            segment.relation == EdgeRelation::PhysicalCable && segment.public_cable_ids.len() > 1
        })
    };
    if requested().next().is_none() {
        return BTreeMap::new();
    }
    if crate::term_graph::is_sealed_term_model(dir) {
        let result = (|| -> anyhow::Result<_> {
            let seal = Seal::from_json(&std::fs::read(dir.join(crate::term_graph::SEAL_FILE))?)?;
            let model =
                model_store::read_normalized(&dir.join(crate::term_graph::MODEL_FILE), &seal)?;
            let wires = PanelWires::new(&model);
            Ok(requested()
                .filter_map(|segment| {
                    let facts = wires
                        .closed_link_between(&segment.from.path, &segment.to.path)
                        .ok()??;
                    same_members(&facts.segments, &segment.public_cable_ids)
                        .then_some((segment.edge_id, facts.segments))
                })
                .collect())
        })();
        return result.unwrap_or_default();
    }
    BTreeMap::new()
}

fn same_members(left: &[String], right: &[String]) -> bool {
    let sorted = |items: &[String]| {
        let mut names = items.to_vec();
        names.sort_unstable();
        names
    };
    sorted(left) == sorted(right)
}
