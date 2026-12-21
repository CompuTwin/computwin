//! RT-ARCH-105 / RT-ARCH-122: the sourced electrical contact catalog.
//!
//! Copper (DAC/AEC) assemblies carry electrical lanes, not fiber strands. Their
//! legs are derived exactly like fiber legs, from active Tx/Rx pairs, but only
//! from the connector facts below. Every entry is transcribed from one public
//! primary specification and carries its citation (document, revision, date,
//! section and table). No pinout is invented: a connector without an entry is
//! rejected by name as a citation gap, never approximated by a similar shell.
//!
//! Position convention (ours, documented in the conventions contract): one
//! catalog position is one high-speed differential pair. Position `i` is the
//! Tx pair of MSA lane `i + 1` and position `lanes + i` is its Rx pair, so the
//! active pair of lane `i + 1` is `(i, lanes + i)`. Which far-end lane a cable
//! wires each pair to is a product fact authored in the assembly's explicit
//! strand map; none of these specifications defines copper breakout wiring.
use std::collections::BTreeMap;

use crate::connector_geometry::{ActiveTxRxPair, ConnectorSpec};

/// Identity of this catalog. A changed fact or convention edits the catalog in place.
pub const ELECTRICAL_CONTACT_CATALOG_VERSION: &str = "computwin.electrical-contacts.v1";

/// Where one catalog fact was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    pub document: &'static str,
    pub publisher: &'static str,
    pub revision: &'static str,
    pub date: &'static str,
    pub section: &'static str,
    pub table: &'static str,
    pub url: &'static str,
}

/// One high-speed electrical lane: its MSA signal names and contact numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ElectricalLane {
    /// Transmitter (host to module) non-inverted and inverted signal names.
    pub tx: (&'static str, &'static str),
    /// Receiver (module to host) non-inverted and inverted signal names.
    pub rx: (&'static str, &'static str),
    /// Contact (pad or pin) numbers of `tx`, non-inverted first.
    pub tx_contacts: (u8, u8),
    /// Contact (pad or pin) numbers of `rx`, non-inverted first.
    pub rx_contacts: (u8, u8),
}

/// A lane-to-port grouping a specification makes mandatory, as ordered port
/// lane lists of zero-based lane ordinals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneGrouping {
    pub ports: &'static [&'static [u8]],
}

/// One sourced electrical connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ElectricalConnector {
    /// Catalog spelling used by specifications (`terminal.connector`).
    pub name: &'static str,
    /// Port-capacity partition form factors this connector is the cage of.
    pub form_factors: &'static [&'static str],
    pub lanes: &'static [ElectricalLane],
    pub contacts: Citation,
    /// SFF-8024 Table 4-1 identifier codes of this module family.
    pub sff8024_identifiers: &'static [u8],
    /// Mandatory lane-to-port groupings for breakouts, when the specification
    /// defines them; `None` when the cable alone decides.
    pub breakout_groupings: Option<(Citation, &'static [LaneGrouping])>,
}

/// SFF-8024 identifier codes (Table 4-1).
pub const SFF8024: Citation = Citation {
    document: "SFF-8024 SFF Module Management Reference Code Tables",
    publisher: "SNIA SFF TWG",
    revision: "4.14",
    date: "2026-06-04",
    section: "4.2",
    table: "Table 4-1 Identifier Values",
    url: "https://members.snia.org/document/dl/26423",
};

const fn lane(
    tx: (&'static str, &'static str),
    rx: (&'static str, &'static str),
    tx_contacts: (u8, u8),
    rx_contacts: (u8, u8),
) -> ElectricalLane {
    ElectricalLane {
        tx,
        rx,
        tx_contacts,
        rx_contacts,
    }
}

/// QSFP-DD Table 1 pads; lanes 1-4 are the classic QSFP+ B-row pads.
const QSFP_DD_LANES: [ElectricalLane; 8] = [
    lane(("Tx1p", "Tx1n"), ("Rx1p", "Rx1n"), (36, 37), (17, 18)),
    lane(("Tx2p", "Tx2n"), ("Rx2p", "Rx2n"), (3, 2), (22, 21)),
    lane(("Tx3p", "Tx3n"), ("Rx3p", "Rx3n"), (33, 34), (14, 15)),
    lane(("Tx4p", "Tx4n"), ("Rx4p", "Rx4n"), (6, 5), (25, 24)),
    lane(("Tx5p", "Tx5n"), ("Rx5p", "Rx5n"), (74, 75), (55, 56)),
    lane(("Tx6p", "Tx6n"), ("Rx6p", "Rx6n"), (41, 40), (60, 59)),
    lane(("Tx7p", "Tx7n"), ("Rx7p", "Rx7n"), (71, 72), (52, 53)),
    lane(("Tx8p", "Tx8n"), ("Rx8p", "Rx8n"), (44, 43), (63, 62)),
];

/// OSFP Table 15-2 pins.
const OSFP_LANES: [ElectricalLane; 8] = [
    lane(("TX1p", "TX1n"), ("RX1p", "RX1n"), (59, 58), (29, 28)),
    lane(("TX2p", "TX2n"), ("RX2p", "RX2n"), (2, 3), (32, 33)),
    lane(("TX3p", "TX3n"), ("RX3p", "RX3n"), (56, 55), (26, 25)),
    lane(("TX4p", "TX4n"), ("RX4p", "RX4n"), (5, 6), (35, 36)),
    lane(("TX5p", "TX5n"), ("RX5p", "RX5n"), (53, 52), (23, 22)),
    lane(("TX6p", "TX6n"), ("RX6p", "RX6n"), (8, 9), (38, 39)),
    lane(("TX7p", "TX7n"), ("RX7p", "RX7n"), (50, 49), (20, 19)),
    lane(("TX8p", "TX8n"), ("RX8p", "RX8n"), (11, 12), (41, 42)),
];

/// SFF-8679 Table 6-1 pads (4-lane QSFP family).
const QSFP_LANES: [ElectricalLane; 4] = [
    lane(("Tx1p", "Tx1n"), ("Rx1p", "Rx1n"), (36, 37), (17, 18)),
    lane(("Tx2p", "Tx2n"), ("Rx2p", "Rx2n"), (3, 2), (22, 21)),
    lane(("Tx3p", "Tx3n"), ("Rx3p", "Rx3n"), (33, 34), (14, 15)),
    lane(("Tx4p", "Tx4n"), ("Rx4p", "Rx4n"), (6, 5), (25, 24)),
];

/// SFF-8419 Table 7-1 contacts (single-lane SFP family).
const SFP_LANES: [ElectricalLane; 1] = [lane(("TD+", "TD-"), ("RD+", "RD-"), (18, 19), (13, 12))];

const OSFP_GROUPINGS: [LaneGrouping; 3] = [
    LaneGrouping {
        ports: &[&[0, 1, 2, 3], &[4, 5, 6, 7]],
    },
    LaneGrouping {
        ports: &[&[0, 1], &[2, 3], &[4, 5], &[6, 7]],
    },
    LaneGrouping {
        ports: &[&[0], &[1], &[2], &[3], &[4], &[5], &[6], &[7]],
    },
];

/// Every sourced electrical connector, in catalog-name order.
pub const ELECTRICAL_CONNECTORS: [ElectricalConnector; 4] = [
    ElectricalConnector {
        name: "Osfp",
        form_factors: &["OSFP"],
        lanes: &OSFP_LANES,
        contacts: Citation {
            document: "OSFP Module Specification",
            publisher: "OSFP MSA",
            revision: "5.22",
            date: "2025-08-09",
            section: "15.3",
            table: "Table 15-2 OSFP connector pin list",
            url: "https://www.osfpmsa.org/assets/pdf/OSFP_Module_Specification_Rev5_22.pdf",
        },
        sff8024_identifiers: &[0x19],
        breakout_groupings: Some((
            Citation {
                document: "OSFP Module Specification",
                publisher: "OSFP MSA",
                revision: "5.22",
                date: "2025-08-09",
                section: "15.4",
                table: "Table 15-3 High-speed signal lane mapping",
                url: "https://www.osfpmsa.org/assets/pdf/OSFP_Module_Specification_Rev5_22.pdf",
            },
            &OSFP_GROUPINGS,
        )),
    },
    ElectricalConnector {
        name: "Qsfp",
        form_factors: &["QSFP", "QSFP28", "QSFP56", "QSFP112"],
        lanes: &QSFP_LANES,
        contacts: Citation {
            document: "SFF-8679 QSFP+ 4X Hardware and Electrical Specification",
            publisher: "SNIA SFF TWG",
            revision: "1.9",
            date: "2025-04-21",
            section: "6.1",
            table: "Table 6-1 Pad Function Definition",
            url: "https://members.snia.org/document/dl/25969",
        },
        sff8024_identifiers: &[0x0D, 0x11, 0x1E],
        breakout_groupings: None,
    },
    ElectricalConnector {
        name: "QsfpDd",
        form_factors: &["QSFP-DD", "QSFP-DD800", "QSFP-DD1600"],
        lanes: &QSFP_DD_LANES,
        contacts: Citation {
            document: "QSFP-DD/QSFP-DD800/QSFP-DD1600 Hardware Specification",
            publisher: "QSFP-DD MSA",
            revision: "7.1",
            date: "2024-06-25",
            section: "4.1",
            table: "Table 1 Pad Function Definition",
            url: "http://www.qsfp-dd.com/wp-content/uploads/2024/07/QSFP-DD-Hardware-Rev7.1.pdf",
        },
        sff8024_identifiers: &[0x18],
        breakout_groupings: None,
    },
    ElectricalConnector {
        name: "Sfp",
        form_factors: &["SFP", "SFP+", "SFP28", "SFP56"],
        lanes: &SFP_LANES,
        contacts: Citation {
            document: "SFF-8419 SFP+ Power and Low Speed Interface",
            publisher: "SNIA SFF TWG",
            revision: "2.0a",
            date: "2026-07-10",
            section: "7.2.1",
            table: "Table 7-1 SFP+ Module and Host Electrical Contact Definition",
            url: "https://members.snia.org/document/dl/25880",
        },
        sff8024_identifiers: &[0x03],
        breakout_groupings: None,
    },
];

/// Connectors whose family is identified in SFF-8024 Table 4-1 but whose
/// contact list has not been transcribed from a primary document. Naming one
/// is a citation gap, never a fallback to a similar shell.
pub const CITATION_GAPS: [(&str, &str); 1] = [(
    "OsfpXd",
    "SFF-8024 Rev 4.14 Table 4-1 identifies OSFP-XD (21h); no primary contact list is catalogued",
)];

/// The sourced entry for `name`, or a by-name citation-gap error.
pub fn electrical_connector(name: &str) -> Result<&'static ElectricalConnector, String> {
    if let Some(entry) = ELECTRICAL_CONNECTORS.iter().find(|c| c.name == name) {
        return Ok(entry);
    }
    if let Some((_, reason)) = CITATION_GAPS.iter().find(|(gap, _)| *gap == name) {
        return Err(format!(
            "electrical connector {name} has a citation gap: {reason}"
        ));
    }
    Err(format!(
        "electrical connector {name} has no sourced contact catalog entry (citation gap); sourced: {}",
        ELECTRICAL_CONNECTORS
            .iter()
            .map(|c| c.name)
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

impl ElectricalConnector {
    /// The connector profile under the documented position convention.
    pub fn profile(&self) -> ConnectorSpec {
        let lanes = u8::try_from(self.lanes.len()).expect("sourced lane count fits u8");
        ConnectorSpec {
            position_count: 2 * lanes,
            active_pairs: (0..lanes)
                .map(|i| ActiveTxRxPair {
                    tx_position: i,
                    rx_position: lanes + i,
                })
                .collect(),
            unused_positions: Vec::new(),
        }
    }
}

/// Profiles of every sourced electrical connector, keyed by catalog name.
pub fn electrical_contact_catalog() -> BTreeMap<String, ConnectorSpec> {
    ELECTRICAL_CONNECTORS
        .iter()
        .map(|c| (c.name.to_owned(), c.profile()))
        .collect()
}
