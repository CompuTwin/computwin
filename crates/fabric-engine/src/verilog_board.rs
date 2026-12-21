//! Board-level facts of parts (RT-ARCH-812 findings 3 and 6): where a part sits on its board
//! (`RT_PLACEMENT`) and which terminals are intentionally unconnected (`RT_NO_CONNECT`).
//!
//! Both are authored facts about one design, so they are Tcl properties on cells and pins, like
//! every other instance fact. [`capture`] validates them against the bound parts and hands them
//! to internal lowering, which stores them on the part's topology component. [`check`] then holds
//! the built connectivity to the declarations:
//!
//! - a terminal of a part whose specification states a `package` (a board part) that is attached
//!   to nothing, and is not declared no-connect, is reported;
//! - a terminal declared no-connect that is attached to something is reported.
//!
//! Only packaged parts are checked for undeclared floating terminals. That is the opt-in: switch
//! ports, spare NIC ports and every design without packages keep their behaviour. Findings
//! refuse the design (there is no warning grade).
use crate::verilog_internal::{canonical, Aliases, Endpoint};
use anyhow::Result;
use fabric_model::internal_topology::ComponentPlacement;
use std::collections::{BTreeMap, BTreeSet};

/// The validated declarations: placement by part path, no-connect terminals by part path.
#[derive(Debug, Default)]
pub(crate) struct BoardFacts {
    pub(crate) placements: BTreeMap<String, ComponentPlacement>,
    pub(crate) no_connect: BTreeMap<String, BTreeSet<String>>,
}

fn reject<T>(message: String) -> Result<T> {
    Err(crate::verilog_constraints::ConstraintRejection::new(message).into())
}

/// Whether a terminal is attached to something: another terminal on its net, a link end, or the
/// boundary of the design. `attachments` maps a net to the endpoints on it; `linked` holds the
/// terminals a link ends on and the faces of their owners.
pub(crate) fn is_attached(
    endpoint: &Endpoint,
    attachments: &crate::verilog::AttachmentPeers<'_>,
    terminal_nets: &dyn crate::verilog_internal::TerminalNetLookup,
    aliases: &Aliases,
    linked: &impl Fn(&Endpoint) -> bool,
) -> Result<bool> {
    let canonical_end = canonical(endpoint, aliases)?;
    let peers = match terminal_nets.net_of(endpoint) {
        Some(net) => attachments.get(net)?.is_some_and(|peers| {
            peers
                .iter()
                .any(|peer| (&peer.owner, &peer.terminal) != (&canonical_end.0, &canonical_end.1))
        }),
        None => false,
    };
    Ok(peers || linked(endpoint) || linked(&canonical_end))
}

/// The finding of one terminal of the part at `path`, in the flat words: `None` when the terminal
/// is held to its declaration.
pub(crate) fn finding(
    hint: Option<&str>,
    path: &str,
    terminal: &str,
    declared: bool,
    attached: bool,
) -> Option<String> {
    let pin = hint
        .map(|name| format!(" (pin {path}/{name})"))
        .unwrap_or_default();
    if declared && attached {
        Some(format!(
            "terminal {terminal} of {path}{pin} is declared no-connect (RT_NO_CONNECT) but is \
             connected"
        ))
    } else if !declared && !attached {
        Some(format!(
            "terminal {terminal} of {path}{pin} is unconnected and not declared no-connect: \
             connect it or declare it with set_property RT_NO_CONNECT true"
        ))
    } else {
        None
    }
}

/// The refusal of `total` findings, the first of which are `shown` (in the flat order).
pub(crate) fn refuse_findings<T>(mut shown: Vec<String>, total: u128) -> Result<T> {
    const SHOWN: u128 = 20;
    shown.truncate(SHOWN as usize);
    let more = if total > SHOWN {
        format!("\n... and {} more", total - SHOWN)
    } else {
        String::new()
    };
    reject(format!(
        "board no-connect check failed, {total} finding(s):\n{}{more}",
        shown.join("\n")
    ))
}

/// The name an author writes for the terminal in a pin selector, when it is the only terminal
/// of its interface.
pub(crate) fn pin_hint(
    bound: &fabric_verilog::specification::BoundSpecification,
    terminal: &str,
) -> Option<String> {
    bound
        .specification
        .interfaces
        .iter()
        .find_map(|(name, interface)| match &interface.binding {
            fabric_verilog::specification::TerminalBinding::Fixed { terminals }
                if terminals.len() == 1 && terminals[0] == terminal =>
            {
                Some(fabric_verilog::identity::escape(name))
            }
            _ => None,
        })
}

/// `validate_non_link_attachments` on the term track (RT-ARCH-1019): every attachment of a pin or
/// bus terminal is an explicit internal link. A terminal's net is looked at per placement context
/// (`build::contexts`, one per parent cell), from the context's first placement in depth-first term
/// order, with the same net resolution the flat attachments come from; the words are the flat
/// words of the first failing context in that order.
pub(crate) fn check_attachments_terms(cx: &crate::build::BuildCx<'_>) -> Result<()> {
    use crate::build::internal::LocalPin;
    use crate::build::{
        board::Parents,
        contexts::contexts,
        parts::{bound_of, Bound},
        wiring::{canonical, net_ends, render_chain, terms_along, Pinned, Structure, WireSource},
        LocalCell,
    };
    use fabric_verilog::specification::{ComponentKind, Granularity, InternalLinkTopology};
    let parents = Parents::of(cx);
    let root = cx.root();
    // The first failing placement (cells from the root) and its words.
    let mut first: Option<(Vec<LocalCell>, String)> = None;
    for &term in parents.terms() {
        let pins = cx.pins(term)?;
        for index in 0..cx.cell_count(term) {
            let cell = LocalCell(index as u32);
            let part = cx.child(term, cell);
            let bound = cx.get::<Bound>(part)?;
            let Some(bound) = bound_of(&bound) else {
                continue;
            };
            let spec = &bound.specification;
            if spec.kind == ComponentKind::InternalLink {
                continue;
            }
            let mut granularity: BTreeMap<&str, Granularity> = BTreeMap::new();
            for interface in spec.interfaces.values() {
                for terminal in interface.binding.terminals() {
                    granularity
                        .entry(terminal.as_str())
                        .or_insert(interface.granularity);
                }
            }
            for (pin, terminal) in spec.terminals.iter().enumerate() {
                let Some(granularity @ (Granularity::Pin | Granularity::Bus)) =
                    granularity.get(terminal.id.as_str()).copied()
                else {
                    continue;
                };
                let pin = LocalPin(pin as u32);
                let Some(net) = pins.net_of_pin(cell, pin) else {
                    continue;
                };
                for context in contexts(cx, &parents, term, &[net])? {
                    let mut chain = context.clone();
                    chain.push(cell);
                    let own = Pinned { chain, pin };
                    let Some(ends) = net_ends(cx, root, &own)? else {
                        continue;
                    };
                    let own_leaf = canonical(cx, root, &own)?;
                    for end in ends {
                        if end.leaf == own_leaf {
                            continue;
                        }
                        let leaf_part = *terms_along(cx, root, &end.leaf.chain)
                            .last()
                            .expect("a part");
                        let other = cx.get::<Bound>(leaf_part)?;
                        let other = bound_of(&other)
                            .map(|b| &b.specification)
                            .expect("a terminal of a part");
                        let me = format!(
                            "{}/{}",
                            render_chain(cx, root, &own_leaf.chain),
                            cx.terminal_id(
                                *terms_along(cx, root, &own_leaf.chain)
                                    .last()
                                    .expect("a part"),
                                own_leaf.pin
                            )?
                        );
                        let there = format!(
                            "{}/{}",
                            render_chain(cx, root, &end.leaf.chain),
                            cx.terminal_id(leaf_part, end.leaf.pin)?
                        );
                        let words = if other.kind != ComponentKind::InternalLink {
                            Some(format!(
                                "{granularity:?} interface at {me} requires an explicit internal-link realization; it attaches to {:?} {there}",
                                other.kind
                            ))
                        } else if granularity == Granularity::Bus
                            && !other
                                .internal_link
                                .as_ref()
                                .is_some_and(|l| l.topology == InternalLinkTopology::SharedBus)
                        {
                            Some(format!(
                                "Bus interface at {me} requires an explicit shared-bus internal link, not point-to-point {}",
                                there.rsplit_once('/').map_or(there.as_str(), |(owner, _)| owner)
                            ))
                        } else {
                            None
                        };
                        if let Some(words) = words {
                            if first.as_ref().map_or(true, |(at, _)| own.chain < *at) {
                                first = Some((own.chain.clone(), words));
                            }
                        }
                    }
                }
            }
        }
    }
    match first {
        Some((_, words)) => Err(anyhow::anyhow!(words)),
        None => Ok(()),
    }
}
