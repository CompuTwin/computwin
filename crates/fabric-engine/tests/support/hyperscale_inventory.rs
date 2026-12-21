#![allow(dead_code)]
//! The inventory of the hyperscale designs by formula (RT-ARCH-833 piece R2): the number of
//! entries of the flat lists of a design, as functions of its dimensions. Every value is a
//! function of the dimensions; none is copied from an output. The engine test
//! `model_inventory_hyperscale.rs` holds them against the flat build at small dimensions; the
//! `fabric-cli` tests hold the 200MW and the full 2GW to them at size.
//!
//! The library structure the formulas read: a 200MW compute rack holds 8 computers and 8 NVLink
//! switch trays joined by 8 x 576 incidences, a compute panel and a leaf panel per leaf rack, a
//! leaf switch per leaf rack and a spine switch per spine rack; a computer is cabled to its leaf by
//! three cables per NIC lane (patch, trunk, patch) and a leaf to the spines by `UPLINKS` cables.
//! A 2GW node rack holds 18 computers and 9 switch trays joined by 72 x 9 x 2 incidences; every
//! cable has two connectors; there is one reachability domain per plane.
use super::closed_form::{self, Cfg};

/// The dimensions of a 200MW-family design.
#[derive(Clone, Copy, Debug)]
pub struct Mw200 {
    pub rows: u128,
    pub racks: u128,
    pub leaf_racks: u128,
    pub uplinks: u128,
    pub spines: u128,
    pub nics: u128,
}

const TRAYS: u128 = 8;
const NVLINK_INCIDENCES_PER_TRAY: u128 = 576;

/// The entries by flat table of a 200MW-family design.
pub fn mw200(d: &Mw200) -> Vec<(&'static str, u128)> {
    let compute_racks = d.rows * d.racks;
    let computers = compute_racks * TRAYS;
    let leaf_racks = d.rows * d.nics * d.leaf_racks;
    let spine_racks = d.nics * d.spines;
    let cables = 3 * computers * d.nics + d.rows * d.leaf_racks * d.uplinks * d.nics;
    vec![
        ("computes", computers),
        ("racks", compute_racks + leaf_racks + spine_racks),
        ("panels", compute_racks + leaf_racks),
        ("switches", computers + leaf_racks + spine_racks),
        ("required_reachability_domains", d.nics),
        ("internal_topology.instances", computers),
        (
            "internal_topology.logical_links",
            computers * NVLINK_INCIDENCES_PER_TRAY,
        ),
        ("connectors", 2 * cables),
    ]
}

/// The entries by flat table of the 2GW design with the dimensions `cfg`.
pub fn gw2(cfg: &Cfg) -> Vec<(&'static str, u128)> {
    let node_racks = (cfg.halls * cfg.rows * cfg.racks) as u128;
    let leaf_racks = (cfg.halls * cfg.rows) as u128 * 4;
    let eor_racks = (cfg.halls * cfg.hp() * cfg.er()) as u128;
    let spine_racks: u128 = (0..cfg.spine_halls)
        .map(|h| cfg.spine_racks_in_hall(h) as u128)
        .sum();
    let incidences = node_racks * 72 * 9 * 2;
    let cables = (2 * cfg.node_lanes() + 3 * cfg.uplink_lanes()) as u128 / 4;
    vec![
        ("computes", cfg.nodes() as u128),
        ("racks", node_racks + leaf_racks + eor_racks + spine_racks),
        (
            "switches",
            (cfg.leaves() + cfg.spines()) as u128 + node_racks * 9,
        ),
        ("required_reachability_domains", closed_form::PLANES as u128),
        ("internal_topology.instances", node_racks * 27),
        ("internal_topology.logical_links", incidences),
        ("internal_topology.required_nvlink_ports", 2 * incidences),
        ("connectors", 2 * cables),
    ]
}
