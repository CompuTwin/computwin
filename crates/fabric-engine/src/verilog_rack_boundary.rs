//! The derived boundary of a rack (RT-ARCH-814 decision 26).
//!
//! A rack is a transparent container: it declares no terminals, and its ports pass nets through
//! as a hall's or a row's do. What its boundary means is therefore what the design's own wiring
//! says, and the one thing the wiring can get wrong is a port bit that means nothing. The rule,
//! checked once per rack module type on both tracks: every port bit of a rack reaches, inside the
//! rack, exactly one thing, either one terminal of a specified part or one other port bit of the
//! same rack (a feed-through). A bit that reaches nothing, or more than one thing, is an error
//! naming the rack module, the port and the bit.
//!
//! A cable end is the end of an edge of the connection graph, not a node of it: where a cable
//! inside the rack is mated to a terminal on the net (a leaf's uplink with its patch cable, both
//! on the net a port bit is wired to), the bit reaches that terminal, and the cable end is
//! counted only when it meets no terminal of a part that is not a cable (the cable's own end
//! leaves through the rack port). A cable end that meets no terminal or two is also refused where
//! the cable is lowered (`endpoint_count_message`); this check covers what no cable states: a port
//! bit that ends on nothing, and two terminals on one net with no cable between them.
//!
//! The instance-enumerated test oracle reads the nets of one placement of each rack module type
//! and the terminals attached to them; the term track (`build::wiring::RackBoundary`) reads the
//! type's nets and `Pins`. Both reduce a bit to a [`Reach`] and call [`check`], so the rule and its
//! words are written once.
use anyhow::{bail, Result};
use fabric_verilog::specification::ComponentKind;

/// What one port bit of a rack reaches inside the rack, each spelled relative to the rack.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Reach {
    /// Terminals of specified parts that are not cables (`<part path>/<terminal>`), one per
    /// canonical terminal.
    pub terminals: Vec<String>,
    /// Cable ends on the net: they count only when no terminal and no other port bit does.
    pub cable_ends: Vec<String>,
    /// The other port bits of the rack on the same net (`<port>[<bit>]`).
    pub ports: Vec<String>,
}

impl Reach {
    /// Add one terminal of a part of `kind`, or nothing for a service relation or an internal link
    /// (they ride the net of the terminal they relate and end nothing).
    pub(crate) fn add(&mut self, kind: ComponentKind, name: String) {
        match kind {
            ComponentKind::ServiceLink | ComponentKind::InternalLink => {}
            ComponentKind::Cable => self.cable_ends.push(name),
            _ => self.terminals.push(name),
        }
    }

    /// The things the bit reaches: its terminals and other port bits, or, when it reaches neither,
    /// the cable ends on its net.
    fn things(&self) -> Vec<&str> {
        let nodes: Vec<&str> = self
            .terminals
            .iter()
            .chain(&self.ports)
            .map(String::as_str)
            .collect();
        if nodes.is_empty() {
            self.cable_ends.iter().map(String::as_str).collect()
        } else {
            nodes
        }
    }
}

/// The rule for one port bit: it reaches exactly one thing.
pub(crate) fn check(module: &str, port: &str, bit: u64, reach: &Reach) -> Result<()> {
    let things = reach.things();
    let subject = format!("rack module {module} port {port} bit {bit}");
    match things.len() {
        1 => Ok(()),
        0 => bail!(
            "{subject} reaches nothing inside the rack: a rack is a transparent container, so \
             every port bit must reach exactly one terminal of a specified part, or one other \
             port bit of the rack"
        ),
        n => bail!(
            "{subject} reaches {n} things inside the rack ({}): a rack is a transparent \
             container, so every port bit must reach exactly one terminal of a specified part, \
             or one other port bit of the rack",
            things
                .iter()
                .take(4)
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
                + if n > 4 { ", ..." } else { "" }
        ),
    }
}
