//! The tier and the valley-free class of a device's vertices, as flags of `tg_vertex`
//! (RT-ARCH-1008, read by `trace` and the `fabric-analysis` routing views, RT-ARCH-1029).
//!
//! The flags sit beside `derive::TERMINAL` (1), `derive::HUB` (2), `derive::SWITCHING` (4) and
//! `folds::TERMINAL_END` (8). They are set from what the part type states, once per term, never
//! per placement: the tier of a switch (`flat_order::device_info_of`) on its port vertices and its crossbar, and
//! the class of the vertices of a compute or NVLink switch part (an endpoint, or never transit).
//! No table is added: the rows `derive` pushed are completed in place.
use super::Val;
use crate::build::flat_order::{device_info_of, Seq, Tier};
use crate::build::parts::{bound_of, Bound};
use crate::build::BuildCx;
use anyhow::Result;
use std::collections::BTreeMap;

/// A vertex of a leaf switch (a port or the crossbar).
pub const TIER_LEAF: i64 = 16;
/// A vertex of a spine switch (a port or the crossbar).
pub const TIER_SPINE: i64 = 32;
/// A vertex of a core switch (a port or the crossbar).
pub const TIER_CORE: i64 = 64;
/// A vertex of a switch whose tier is none of leaf, spine, core (a Generic role: a switch the
/// design gives no up/down rank; an NVLink switch is class `CLASS_BLOCKED`, not this).
pub const TIER_GENERIC: i64 = 1024;
/// A port vertex of a compute device (a NIC): an endpoint that never transits.
pub const CLASS_ENDPOINT: i64 = 128;
/// A vertex owned by a compute or NVLink switch device that never transits (its crossbar).
pub const CLASS_BLOCKED: i64 = 512;

/// What a part type's vertices are flagged with: `(port flags, other flags)`.
fn flags_of(seq: Seq, tier: Option<Tier>, nvswitch: bool) -> (i64, i64) {
    if nvswitch {
        return (CLASS_BLOCKED, CLASS_BLOCKED);
    }
    match seq {
        Seq::Compute => (CLASS_ENDPOINT, CLASS_BLOCKED),
        // The ports of a switch and its `#crossbar` carry the tier of the switch in the flat graph.
        Seq::Switch => {
            let flag = match tier {
                Some(Tier::Leaf) => TIER_LEAF,
                Some(Tier::Spine) => TIER_SPINE,
                Some(Tier::Core) => TIER_CORE,
                _ => TIER_GENERIC,
            };
            (flag, flag)
        }
    }
}

/// Complete the `tg_vertex` rows of every device part type with its tier and class flags.
pub fn add_vertex_classes(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    graph: &mut super::TermGraphs,
) -> Result<()> {
    let mut by_term: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
    for term in cx.ids().keys() {
        let bound = cx.get::<Bound>(term)?;
        let Some(bound) = bound_of(&bound) else {
            continue;
        };
        let Some(info) = device_info_of(bound)? else {
            continue;
        };
        by_term.insert(
            i64::from(term.0),
            flags_of(info.seq, info.tier, info.nvswitch),
        );
    }
    apply_vertex_classes(model, graph, &by_term);
    Ok(())
}

/// Recompute class and tier metadata from the sealed term's specification binding.
pub(super) fn add_stored_vertex_classes(
    stored: &crate::model_store::StoredModel,
    graph: &mut super::TermGraphs,
) -> Result<()> {
    let mut by_term = BTreeMap::new();
    for (&term, binding) in &stored.bindings.terms {
        let bound = crate::verilog_persistence::bound_from_tables(
            &stored.bindings.specifications,
            &stored.bindings.bindings,
            binding,
        )?;
        if let Some(info) = device_info_of(&bound)? {
            by_term.insert(
                i64::from(term.0),
                flags_of(info.seq, info.tier, info.nvswitch),
            );
        }
    }
    apply_vertex_classes(&stored.model, graph, &by_term);
    Ok(())
}

fn apply_vertex_classes(
    model: &fabric_model::normalized::Model,
    graph: &mut super::TermGraphs,
    by_term: &BTreeMap<i64, (i64, i64)>,
) {
    if let Some(rows) = graph.tables.get_mut("tg_vertex") {
        for row in rows.iter_mut() {
            let Val::Int(term) = row[0] else { continue };
            let key = fabric_model::normalized::TermKey(term as u32);
            let source = model
                .terms
                .get(&key)
                .and_then(|term| term.variant_of)
                .unwrap_or(key);
            let Some(&(ports, other)) = by_term.get(&i64::from(source.0)) else {
                continue;
            };
            // `kind` is `port` for a port vertex; the crossbar and every other vertex is `other`.
            let is_port = matches!(&row[2], Val::Text(kind) if kind == "port");
            if let Val::Int(flags) = &mut row[6] {
                *flags |= if is_port { ports } else { other };
            }
        }
    }
}
