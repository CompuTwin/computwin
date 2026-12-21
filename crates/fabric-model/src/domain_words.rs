//! The words for the members of a reachability domain (RT-ARCH-808), shared by the graph checks
//! and by the composed summaries, which cannot name `fabric-validate`.

use std::collections::BTreeSet;

/// What one member of a domain is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemberKind {
    /// A compute NIC, the logical network port of a computer.
    Nic,
    /// A terminal of a part, by the protocol of its mode (`power`, `usb`, `jtag`, ...).
    Protocol(String),
}

/// The words for the members of a domain and for what conducts between them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vocabulary {
    /// The members, plural: "NICs", "power terminals", "USB/JTAG endpoints".
    pub members: String,
    /// One conductor between them: "fabric cable", "power cord", "USB/JTAG cable".
    pub conductor: String,
    /// The forwarding equipment between members, plural: "switches", "PDUs/UPSes".
    pub devices: String,
}

impl Vocabulary {
    /// The one rule: a domain of NICs is a fabric of cables, a domain of power terminals is
    /// joined by power cords, and any other domain is endpoints of its protocols joined by cables
    /// of the same protocols. A domain whose members are not known is plain terminals.
    pub fn of(kinds: &BTreeSet<MemberKind>) -> Self {
        let power = MemberKind::Protocol("power".to_string());
        if kinds.is_empty() {
            return Self {
                members: "terminals".to_string(),
                conductor: "cable or internal link".to_string(),
                devices: "devices".to_string(),
            };
        }
        if kinds.len() == 1 && kinds.contains(&MemberKind::Nic) {
            return Self {
                members: "NICs".to_string(),
                conductor: "fabric cable".to_string(),
                devices: "switches".to_string(),
            };
        }
        if kinds.len() == 1 && kinds.contains(&power) {
            return Self {
                members: "power terminals".to_string(),
                conductor: "power cord".to_string(),
                devices: "PDUs/UPSes".to_string(),
            };
        }
        let names = kinds
            .iter()
            .map(|kind| match kind {
                MemberKind::Nic => "NIC".to_string(),
                MemberKind::Protocol(protocol) => protocol_display(protocol),
            })
            .collect::<Vec<_>>()
            .join("/");
        Self {
            members: format!("{names} endpoints"),
            conductor: format!("{names} cable"),
            devices: format!("{names} hubs and switches"),
        }
    }
}

/// A protocol as a reader writes it.
pub fn protocol_display(protocol: &str) -> String {
    match protocol {
        "usb" | "jtag" | "uart" | "spi" | "i2c" | "i2s" | "sd" | "pcie" | "ddr" | "sata"
        | "sas" => protocol.to_uppercase(),
        "nvlink" => "NVLink".to_string(),
        "infiniband" => "InfiniBand".to_string(),
        "ethernet" => "Ethernet".to_string(),
        other => other.to_string(),
    }
}
