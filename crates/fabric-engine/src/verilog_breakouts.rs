//! Specification-level port breakouts and non-link (pin/bus) interfaces.
//!
//! A computer or switch breakout names one parent terminal and its ordered
//! branch terminals, all of them native ports. The parent and its branches are
//! mutually exclusive physical uses. A capacity partition that touches them
//! must have exactly the ordered branches as its slices. Configured branch
//! links must use a parent protocol and fit the parent's known maximum rate.
//! An N-ended cable harness lowers to one typed RT-ARCH-105 cable assembly
//! (`verilog_harness.rs`); native cables and GraphIR mate keys still join
//! exactly two equal connector ends.
//!
//! Pin and bus interfaces have no cable, panel or network-port meaning. They
//! belong to internal components, and every attachment is an explicit
//! internal link; a bus attachment needs a typed shared bus.
use anyhow::{bail, ensure, Context, Result};
use fabric_verilog::{
    identity::escape,
    specification::{
        BoundSpecification, ComponentKind, ComponentSpecification, Granularity,
        InternalLinkTopology, Protocol,
    },
};

/// Maximum bound rate of a terminal; unknown when any of its modes is unknown.
pub(crate) fn max_rate(bound: &BoundSpecification, terminal: &str) -> Option<u64> {
    let terminal = bound
        .specification
        .terminals
        .iter()
        .find(|t| t.id == terminal)?;
    terminal
        .modes
        .iter()
        .map(|m| bound.modes.get(m).and_then(|mode| mode.rate_bps))
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .max()
}

pub(crate) fn protocols(bound: &BoundSpecification, terminal: &str) -> Vec<Protocol> {
    bound
        .specification
        .terminals
        .iter()
        .find(|t| t.id == terminal)
        .map(|t| {
            t.modes
                .iter()
                .filter_map(|m| bound.modes.get(m).map(|mode| mode.protocol))
                .collect()
        })
        .unwrap_or_default()
}

/// Admit a bound specification's breakouts, or reject what has no native mapping.
pub(crate) fn validate(
    catalog: &crate::verilog_harness::Catalog,
    path: &str,
    bound: &BoundSpecification,
) -> Result<()> {
    let spec = &bound.specification;
    if spec.breakouts.is_empty() {
        return Ok(());
    }
    match spec.kind {
        ComponentKind::Computer | ComponentKind::Switch => {}
        // An N-ended harness is one typed RT-ARCH-105 assembly, never an
        // N-ended mate key; binary cables keep exactly two equal ends.
        ComponentKind::Cable => return crate::verilog_harness::validate(catalog, path, bound),
        kind => bail!(
            "unsupported breakout lowering at {path}; only computer and switch port breakouts have a native mapping, not {kind:?}"
        ),
    }
    for breakout in &spec.breakouts {
        for id in std::iter::once(&breakout.upstream).chain(&breakout.downstream) {
            let terminal = spec
                .terminals
                .iter()
                .find(|t| &t.id == id)
                .context("validated breakout terminal")?;
            ensure!(
                terminal.lane_group.is_none(),
                "unsupported lane-face breakout lowering at {path}/{}; device breakouts map whole-link terminals",
                escape(id)
            );
            ensure!(
                terminal.logical_index.is_some(),
                "breakout terminal {path}/{} requires a logical port index",
                escape(id)
            );
        }
        let maximum = max_rate(bound, &breakout.upstream);
        for partition in &spec.port_capacity_partitions {
            if !partition.slices.iter().any(|slice| {
                slice.terminal == breakout.upstream || breakout.downstream.contains(&slice.terminal)
            }) {
                continue;
            }
            ensure!(
                partition
                    .slices
                    .iter()
                    .map(|slice| &slice.terminal)
                    .eq(breakout.downstream.iter()),
                "breakout {} at {path} disagrees with port capacity partition {}: its slices must be exactly the ordered branches",
                breakout.id,
                partition.id
            );
            if let Some(maximum) = maximum {
                ensure!(
                    partition.capacity_bps == maximum,
                    "breakout {} at {path}: partition {} capacity {} differs from upstream {} maximum rate {maximum}",
                    breakout.id,
                    partition.id,
                    partition.capacity_bps,
                    breakout.upstream
                );
            }
        }
    }
    Ok(())
}

/// Pin and bus interfaces belong to internal components; cables, panels,
/// service relations and network devices carry links or lanes.
pub(crate) fn validate_non_link_owner(
    path: &str,
    spec: &ComponentSpecification,
    name: &str,
    granularity: Granularity,
) -> Result<()> {
    ensure!(
        crate::verilog_internal::kind(spec.kind, false).is_some(),
        "{:?} at {path}/{} cannot carry {granularity:?} granularity; pin and bus interfaces belong to internal components realized by explicit internal links",
        spec.kind,
        escape(name)
    );
    if spec.kind == ComponentKind::InternalLink && granularity == Granularity::Bus {
        ensure!(
            spec.internal_link
                .as_ref()
                .is_some_and(|l| l.topology == InternalLinkTopology::SharedBus),
            "internal link {path}/{} declares Bus granularity without a shared-bus topology",
            escape(name)
        );
    }
    Ok(())
}
