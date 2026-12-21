//! RT-ARCH-105: passive multi-ended cable assemblies above binary segments.
//!
//! A [`CableAssemblyDef`] is one orderable, jointly routed and jointly failing
//! passive assembly whose terminations are not exactly two connector ends:
//! fanout harnesses, merge harnesses, one-sided pigtails and splice-terminated
//! harnesses. It is deliberately not a `ConnectorDef` mate group. Every binary
//! mate key keeps exactly two equal-profile connector ends; an assembly owns no
//! `ConnectorDef` and no mate key at all.
//!
//! The assembly identity is the single public GraphIR segment listed by
//! every logical leg it carries (`ConnectionDef.segment_cable_ids`), so failing
//! that one segment removes every leg exactly once and BOM egress counts the
//! assembly once, independently of its leg count.
//!
//! Active lanes are never inferred from strand count. A logical leg is valid
//! only when one catalogued active Tx/Rx pair of one mated terminal maps,
//! position for position, onto one catalogued active pair of another mated
//! terminal through the explicit strand map. Strands that carry no active pair
//! (for example the four unused MPO12 positions) remain passive inventory.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::connector_geometry::{CheckedConnectorCatalog, ConnectorSpec};
use crate::{CableMedium, FabricDef, PartSpec};

/// Version of the persisted assembly record; readers reject any other value. Records carry
/// many-to-many `peer` terminals, electrical media whose contact lanes come only from the
/// sourced electrical contact catalog, and multi-segment legs.
pub const CABLE_ASSEMBLY_SCHEMA_VERSION: u32 = 1;

/// One zero-based physical position of one assembly terminal.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssemblyPosition {
    pub terminal: String,
    pub position: u16,
}

/// One passive strand joining exactly two terminal positions.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssemblyStrand {
    pub a: AssemblyPosition,
    pub b: AssemblyPosition,
}

/// Explicit terminal role. Fanout (`branch`) and merge (`merge_input`) roles
/// are never mixed within one assembly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssemblyTerminalRole {
    /// The single shared trunk end every strand touches.
    Common,
    /// One fanout leg end.
    Branch,
    /// One input of a merge harness.
    MergeInput,
    /// A bare, unconnectorized end (one-sided pigtail).
    Pigtail,
    /// An end joined by a splice to another physical segment.
    Splice,
    /// One end of a many-to-many assembly: no shared trunk, and
    /// every strand joins two distinct authored terminals.
    Peer,
}

/// Typed termination state; absence of a peer is never a singleton mate key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum AssemblyTermination {
    /// Connectorized and mated to one whole physical face. `lane_ports` are the
    /// face's ordered active-pair ports (one per catalogued active pair).
    Mated {
        bind_port: String,
        lane_ports: Vec<String>,
    },
    /// Connectorized and deliberately left unmated (a dark leg).
    ///
    /// Payload-free states are empty struct variants, not unit variants:
    /// serde drains every key of an internally tagged unit variant, so only
    /// this form lets `deny_unknown_fields` reject `{"state":"unmated","x":1}`
    /// (RT-ARCH-764). They still serialize as `{"state":"unmated"}`.
    Unmated {},
    /// No connector: bare strands awaiting field termination.
    Unterminated {},
    /// Spliced to the named physical segment.
    Spliced { segment_cable_id: String },
    /// Membership: the ends of owned binary member segments meet
    /// here. The assembly itself has no connector at this terminal; each
    /// member keeps its own two-ended connectors and mate key.
    Grouped {},
}

impl AssemblyTermination {
    fn state(&self) -> &'static str {
        match self {
            Self::Mated { .. } => "mated",
            Self::Unmated {} => "unmated",
            Self::Unterminated {} => "unterminated",
            Self::Spliced { .. } => "spliced",
            Self::Grouped {} => "grouped",
        }
    }
}

/// One assembly termination with its physical position capacity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CableAssemblyTerminal {
    pub id: String,
    pub role: AssemblyTerminalRole,
    /// Catalog connector spelling; absent exactly for pigtail and splice ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_type: Option<String>,
    pub positions: u16,
    pub termination: AssemblyTermination,
}

impl CableAssemblyTerminal {
    /// The strands of one leg that lands on this terminal (RT-ARCH-968): the positions one
    /// logical lane of its connector carries, by the rule of a plain cable
    /// (`ConnectorSpec::lane_positions`). A branch of one lane carries its whole shell, ground
    /// included; a branch of several lanes has one lane per active pair, two positions each.
    pub fn leg_strands(&self) -> u16 {
        let lanes = match &self.termination {
            AssemblyTermination::Mated { lane_ports, .. } => lane_ports.len(),
            _ => 1,
        };
        if lanes <= 1 {
            self.positions
        } else {
            crate::connector_geometry::ACTIVE_PAIR_POSITIONS
        }
    }
}

/// One authored binary member segment owned by a membership assembly. Its two ends meet at two
/// distinct `grouped` terminals.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssemblyMember {
    pub segment_cable_id: String,
    pub a_terminal: String,
    pub b_terminal: String,
}

/// One passive multi-ended assembly with one inventory, BOM, route and
/// failure identity.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CableAssemblyDef {
    pub schema_version: u32,
    /// Stable identity: also the single public physical segment of every leg.
    pub id: String,
    /// Exact authored BOM identity, counted once per assembly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<PartSpec>,
    pub medium: CableMedium,
    /// Authored stock length of the whole jointly routed assembly. Absent means
    /// unknown; it is never derived from geometry or leg count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_nm: Option<crate::length::Length>,
    /// Common terminal first, then the other terminals in authored order.
    pub terminals: Vec<CableAssemblyTerminal>,
    /// Canonical strand map: each strand's `a` precedes `b` in terminal order,
    /// and strands ascend by `a`.
    pub strands: Vec<AssemblyStrand>,
    /// Membership form: authored binary member segments, ascending by
    /// segment id. Exclusive with `strands`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<AssemblyMember>,
}

impl PartialEq for CableAssemblyDef {
    /// Exact canonical equality.
    fn eq(&self, other: &Self) -> bool {
        self.schema_version == other.schema_version
            && self.id == other.id
            && self.medium == other.medium
            && self.length_nm == other.length_nm
            && self.terminals == other.terminals
            && self.strands == other.strands
            && self.members == other.members
            && self.part == other.part
    }
}

/// One validated logical leg: an active pair carried end to end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssemblyLeg {
    pub assembly: String,
    pub from_terminal: String,
    pub from_pair: usize,
    pub to_terminal: String,
    pub to_pair: usize,
    /// True when the Tx position maps onto the peer's Rx position.
    pub crossed: bool,
}

fn single_line(kind: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.contains(['\n', '\r']) {
        return Err(format!("{kind} must be a non-empty single-line identity"));
    }
    Ok(())
}

impl CableAssemblyDef {
    /// The strand counts the legs of this assembly may have: [`CableAssemblyTerminal::leg_strands`]
    /// of each of its branch terminals (RT-ARCH-968).
    pub fn leg_strand_counts(&self) -> BTreeSet<u16> {
        self.terminals
            .iter()
            .filter(|terminal| terminal.role == AssemblyTerminalRole::Branch)
            .map(CableAssemblyTerminal::leg_strands)
            .collect()
    }

    /// True for copper media, whose legs come only from the sourced
    /// electrical contact catalog.
    pub fn is_electrical(&self) -> bool {
        matches!(self.medium, CableMedium::Copper)
    }

    /// A terminal whose connector specification mandates lane-to-port
    /// groupings (OSFP Table 15-3) may split its lanes over several far
    /// terminals only along one of those groupings.
    fn check_sourced_groupings(&self, legs: &[AssemblyLeg]) -> Result<(), String> {
        let id = &self.id;
        for terminal in &self.terminals {
            let Some(connector) = &terminal.connector_type else {
                continue;
            };
            // An authored connector has no mandated groupings.
            let Ok(entry) = crate::electrical_contacts::electrical_connector(connector) else {
                continue;
            };
            let Some((citation, groupings)) = entry.breakout_groupings else {
                continue;
            };
            let mut groups: BTreeMap<&str, BTreeSet<u8>> = BTreeMap::new();
            for leg in legs {
                let (near, far) = if leg.from_terminal == terminal.id {
                    ((leg.from_pair), leg.to_terminal.as_str())
                } else if leg.to_terminal == terminal.id {
                    ((leg.to_pair), leg.from_terminal.as_str())
                } else {
                    continue;
                };
                groups
                    .entry(far)
                    .or_default()
                    .insert(u8::try_from(near).map_err(|e| e.to_string())?);
            }
            if groups.len() < 2 {
                continue;
            }
            let conforms = groupings.iter().any(|grouping| {
                groups.values().all(|group| {
                    grouping
                        .ports
                        .iter()
                        .any(|port| port.iter().copied().collect::<BTreeSet<_>>() == *group)
                })
            });
            if !conforms {
                return Err(format!(
                    "cable assembly {id} terminal {} splits {connector} lanes {:?} over its far terminals, which is not a lane grouping of {} {} {} {}",
                    terminal.id,
                    groups.values().collect::<Vec<_>>(),
                    citation.document,
                    citation.revision,
                    citation.section,
                    citation.table
                ));
            }
        }
        Ok(())
    }

    /// The GraphIR public segment and failure-domain identity of this assembly.
    pub fn segment_identity(&self) -> &str {
        &self.id
    }

    fn terminal_index(&self) -> BTreeMap<&str, usize> {
        self.terminals
            .iter()
            .enumerate()
            .map(|(index, terminal)| (terminal.id.as_str(), index))
            .collect()
    }

    /// Membership form: only grouped peer terminals, no strands,
    /// canonical distinct members whose ends meet at two distinct terminals,
    /// and every terminal's capacity equal to the member ends it groups.
    fn validate_members(&self, index: &BTreeMap<&str, usize>) -> Result<(), String> {
        let id = &self.id;
        if !self.strands.is_empty() {
            return Err(format!(
                "cable assembly {id} mixes a strand map with member segments"
            ));
        }
        if let Some(terminal) = self.terminals.iter().find(|t| {
            t.role != AssemblyTerminalRole::Peer || t.termination != AssemblyTermination::Grouped {}
        }) {
            return Err(format!(
                "cable assembly {id} terminal {} must be a grouped peer terminal in a membership assembly",
                terminal.id
            ));
        }
        let mut ends = vec![0u16; self.terminals.len()];
        let mut previous: Option<&AssemblyMember> = None;
        for member in &self.members {
            single_line("cable assembly member segment", &member.segment_cable_id)?;
            if member.segment_cable_id == *id {
                return Err(format!("cable assembly {id} lists itself as a member"));
            }
            if previous.is_some_and(|p| p.segment_cable_id >= member.segment_cable_id) {
                return Err(format!(
                    "cable assembly {id} members are not distinct and ascending by segment id"
                ));
            }
            previous = Some(member);
            let (Some(&a), Some(&b)) = (
                index.get(member.a_terminal.as_str()),
                index.get(member.b_terminal.as_str()),
            ) else {
                return Err(format!(
                    "cable assembly {id} member {} names an unknown terminal",
                    member.segment_cable_id
                ));
            };
            if a >= b {
                return Err(format!(
                    "cable assembly {id} member {} must join two distinct terminals, earlier terminal first",
                    member.segment_cable_id
                ));
            }
            for terminal in [a, b] {
                ends[terminal] = ends[terminal]
                    .checked_add(1)
                    .ok_or_else(|| format!("cable assembly {id} terminal capacity overflows"))?;
            }
        }
        for (terminal, count) in self.terminals.iter().zip(ends) {
            if terminal.positions != count {
                return Err(format!(
                    "cable assembly {id} terminal {} declares {} positions but groups {count} member ends",
                    terminal.id, terminal.positions
                ));
            }
        }
        Ok(())
    }

    /// Catalog-independent structural validation: identities, roles,
    /// termination states and an exact, canonical, capacity-conserving strand
    /// bijection. Every position of every terminal belongs to exactly one strand.
    pub fn validate_shape(&self) -> Result<(), String> {
        let id = &self.id;
        crate::format_id::admit_format(
            "cable assembly schema",
            &self.schema_version.to_string(),
            &CABLE_ASSEMBLY_SCHEMA_VERSION.to_string(),
        )
        .map_err(|message| format!("cable assembly {id}: {message}"))?;
        single_line("cable assembly id", id)?;
        if self.length_nm == Some(crate::length::Length::ZERO) {
            return Err(format!("cable assembly {id} has a zero length"));
        }
        if self.terminals.len() < 2 {
            return Err(format!("cable assembly {id} needs at least two terminals"));
        }
        let index = self.terminal_index();
        if index.len() != self.terminals.len() {
            return Err(format!("cable assembly {id} repeats a terminal identity"));
        }
        let mut roles = BTreeMap::<&'static str, usize>::new();
        let mut connectorized = 0usize;
        for (position, terminal) in self.terminals.iter().enumerate() {
            single_line("cable assembly terminal id", &terminal.id)?;
            if terminal.positions == 0 {
                return Err(format!(
                    "cable assembly {id} terminal {} has no positions",
                    terminal.id
                ));
            }
            use AssemblyTerminalRole as R;
            use AssemblyTermination as T;
            let consistent = match (terminal.role, &terminal.termination) {
                (
                    R::Common | R::Branch | R::MergeInput | R::Peer,
                    T::Mated { .. } | T::Unmated {},
                ) => true,
                (R::Pigtail, T::Unterminated {}) | (R::Splice, T::Spliced { .. }) => true,
                (R::Peer, T::Grouped {}) => !self.members.is_empty(),
                _ => false,
            };
            if !consistent {
                return Err(format!(
                    "cable assembly {id} terminal {} role {:?} contradicts termination {}",
                    terminal.id,
                    terminal.role,
                    terminal.termination.state()
                ));
            }
            let has_connector = matches!(terminal.termination, T::Mated { .. } | T::Unmated {});
            if has_connector != terminal.connector_type.is_some() {
                return Err(format!(
                    "cable assembly {id} terminal {} connector presence contradicts termination {}",
                    terminal.id,
                    terminal.termination.state()
                ));
            }
            connectorized += usize::from(has_connector);
            match &terminal.termination {
                T::Mated {
                    bind_port,
                    lane_ports,
                } => {
                    single_line("cable assembly bind port", bind_port)?;
                    let unique: BTreeSet<_> = lane_ports.iter().collect();
                    if unique.len() != lane_ports.len() {
                        return Err(format!(
                            "cable assembly {id} terminal {} repeats a lane port",
                            terminal.id
                        ));
                    }
                }
                T::Spliced { segment_cable_id } => {
                    single_line("cable assembly splice segment", segment_cable_id)?;
                    if segment_cable_id == id {
                        return Err(format!("cable assembly {id} splices to itself"));
                    }
                }
                T::Unmated {} | T::Unterminated {} | T::Grouped {} => {}
            }
            if terminal.role == R::Common && position != 0 {
                return Err(format!(
                    "cable assembly {id} must list its common terminal first"
                ));
            }
            *roles
                .entry(match terminal.role {
                    R::Common => "common",
                    R::Branch => "branch",
                    R::MergeInput => "merge_input",
                    R::Pigtail => "pigtail",
                    R::Splice => "splice",
                    R::Peer => "peer",
                })
                .or_default() += 1;
        }
        // A many-to-many assembly has only peer (and pigtail/splice) ends; a
        // fanout or merge assembly has exactly one common trunk end.
        let many = roles.contains_key("peer");
        if many {
            if ["common", "branch", "merge_input"]
                .iter()
                .any(|role| roles.contains_key(role))
            {
                return Err(format!(
                    "cable assembly {id} mixes peer terminals with a common, branch or merge input terminal"
                ));
            }
            if roles["peer"] < 2 {
                return Err(format!(
                    "cable assembly {id} needs at least two peer terminals"
                ));
            }
        } else if roles.get("common") != Some(&1) {
            return Err(format!(
                "cable assembly {id} needs exactly one common terminal"
            ));
        }
        if roles.contains_key("branch") && roles.contains_key("merge_input") {
            return Err(format!(
                "cable assembly {id} mixes fanout branches and merge inputs"
            ));
        }
        // Two connector ends of one size are an ordinary binary cable; ends of different sizes
        // are a harness whose common end is the plug (RT-ARCH-1000).
        if self.terminals.len() == 2
            && connectorized == 2
            && self.terminals[0].positions == self.terminals[1].positions
        {
            return Err(format!(
                "cable assembly {id} has exactly two connector ends of one size; it is an ordinary binary cable: author it as a plain cable with two whole lane faces (RT-ARCH-1004), with no breakouts or strand map; ends of different sizes are a harness whose common end is the plug (RT-ARCH-1000)"
            ));
        }
        if !self.members.is_empty() {
            return self.validate_members(&index);
        }
        let mut seen = BTreeSet::new();
        let mut previous: Option<&AssemblyStrand> = None;
        for strand in &self.strands {
            for end in [&strand.a, &strand.b] {
                let terminal = index.get(end.terminal.as_str()).ok_or_else(|| {
                    format!(
                        "cable assembly {id} strand names unknown terminal {}",
                        end.terminal
                    )
                })?;
                if end.position >= self.terminals[*terminal].positions {
                    return Err(format!(
                        "cable assembly {id} strand position {}:{} exceeds {} positions",
                        end.terminal, end.position, self.terminals[*terminal].positions
                    ));
                }
                if !seen.insert((end.terminal.as_str(), end.position)) {
                    return Err(format!(
                        "cable assembly {id} position {}:{} belongs to more than one strand",
                        end.terminal, end.position
                    ));
                }
            }
            let order = |end: &AssemblyPosition| (index[end.terminal.as_str()], end.position);
            if many {
                if index[strand.a.terminal.as_str()] >= index[strand.b.terminal.as_str()] {
                    return Err(format!(
                        "cable assembly {id} strand {}:{}-{}:{} must join two distinct terminals, earlier terminal first",
                        strand.a.terminal, strand.a.position, strand.b.terminal, strand.b.position
                    ));
                }
            } else if index[strand.a.terminal.as_str()] != 0
                || index[strand.b.terminal.as_str()] == 0
            {
                return Err(format!(
                    "cable assembly {id} strand {}:{}-{}:{} must join the common terminal to one other terminal, common end first",
                    strand.a.terminal, strand.a.position, strand.b.terminal, strand.b.position
                ));
            }
            if let Some(previous) = previous {
                if order(&previous.a) >= order(&strand.a) {
                    return Err(format!(
                        "cable assembly {id} strands are not in canonical ascending order"
                    ));
                }
            }
            previous = Some(strand);
        }
        let capacity: usize = self
            .terminals
            .iter()
            .map(|terminal| usize::from(terminal.positions))
            .sum();
        // A fanout harness whose common end is a plug may leave lanes of that plug unwired
        // (RT-ARCH-1000): every position of every other terminal is mapped, and the common
        // positions not in the strand map are empty. Every other assembly conserves capacity.
        if roles.contains_key("branch") {
            let branch_capacity: usize = self
                .terminals
                .iter()
                .filter(|terminal| terminal.role != AssemblyTerminalRole::Common)
                .map(|terminal| usize::from(terminal.positions))
                .sum();
            if self.strands.len() != branch_capacity
                || self.strands.len() > usize::from(self.terminals[0].positions)
            {
                return Err(format!(
                    "cable assembly {id} is not capacity conserving: {} strands map {branch_capacity} branch positions of a common terminal of {} positions",
                    self.strands.len(),
                    self.terminals[0].positions
                ));
            }
            return Ok(());
        }
        if seen.len() != capacity {
            return Err(format!(
                "cable assembly {id} is not capacity conserving: {} of {capacity} positions are mapped",
                seen.len()
            ));
        }
        Ok(())
    }

    /// Mapping of every `(terminal, position)` to its strand peer.
    fn peers(&self) -> BTreeMap<(&str, u16), (&str, u16)> {
        let mut peers = BTreeMap::new();
        for strand in &self.strands {
            let a = (strand.a.terminal.as_str(), strand.a.position);
            let b = (strand.b.terminal.as_str(), strand.b.position);
            peers.insert(a, b);
            peers.insert(b, a);
        }
        peers
    }

    /// Every active leg the strand map carries between mated or unmated
    /// connectorized terminals, derived only from catalogued active pairs.
    /// An active pair split across two terminals or two pairs is rejected.
    pub fn active_legs(
        &self,
        catalog: &CheckedConnectorCatalog,
    ) -> Result<Vec<AssemblyLeg>, String> {
        self.validate_shape()?;
        if !self.members.is_empty() {
            // Membership legs are the members themselves, not strand legs.
            return Ok(Vec::new());
        }
        let id = &self.id;
        // Optical assemblies use the supplied neutral connector catalog;
        // electrical ones only the sourced electrical contact catalog.
        let electrical = self.is_electrical();
        let mut profiles: BTreeMap<&str, ConnectorSpec> = BTreeMap::new();
        for terminal in &self.terminals {
            let Some(connector) = &terminal.connector_type else {
                continue;
            };
            let profile = if electrical {
                // The one answer for copper: a sourced cage or an authored electrical entry.
                catalog
                    .electrical_profile(connector)
                    .map_err(|gap| format!("cable assembly {id} terminal {}: {gap}", terminal.id))?
            } else {
                // The built-in catalog also holds electrical cage profiles.
                if crate::electrical_contacts::electrical_connector(connector).is_ok() {
                    return Err(format!(
                        "fiber cable assembly {id} terminal {} uses electrical connector {connector}",
                        terminal.id
                    ));
                }
                catalog.profiles().get(connector).cloned().ok_or_else(|| {
                    format!(
                        "cable assembly {id} terminal {} uses uncatalogued connector {connector}",
                        terminal.id
                    )
                })?
            };
            profile.validate().map_err(|error| error.to_string())?;
            if u16::from(profile.position_count) != terminal.positions {
                return Err(format!(
                    "cable assembly {id} terminal {} has {} positions but connector {connector} has {}",
                    terminal.id, terminal.positions, profile.position_count
                ));
            }
            if let AssemblyTermination::Mated { lane_ports, .. } = &terminal.termination {
                if lane_ports.len() != profile.active_pairs.len() {
                    return Err(format!(
                        "cable assembly {id} terminal {} names {} lane ports but connector {connector} has {} active pairs",
                        terminal.id,
                        lane_ports.len(),
                        profile.active_pairs.len()
                    ));
                }
            }
            profiles.insert(terminal.id.as_str(), profile);
        }
        let peers = self.peers();
        // A fanout or merge assembly carries pairs only from its common
        // terminal; a many-to-many assembly from every peer terminal, each leg
        // recorded once from its earlier terminal.
        let many = self
            .terminals
            .iter()
            .any(|t| t.role == AssemblyTerminalRole::Peer);
        let what = |terminal: usize| {
            if many {
                ""
            } else if terminal == 0 {
                "common "
            } else {
                ""
            }
        };
        let mut legs = Vec::new();
        let mut carried = BTreeSet::new();
        for (index, terminal) in self.terminals.iter().enumerate() {
            if !many && index > 0 {
                break;
            }
            let Some(near) = profiles.get(terminal.id.as_str()) else {
                continue;
            };
            for (pair_index, pair) in near.active_pairs.iter().enumerate() {
                if carried.contains(&(terminal.id.as_str(), pair_index)) {
                    continue;
                }
                let tx = peers.get(&(terminal.id.as_str(), u16::from(pair.tx_position)));
                let rx = peers.get(&(terminal.id.as_str(), u16::from(pair.rx_position)));
                let (tx, rx) = match (tx, rx) {
                    (Some(tx), Some(rx)) => (*tx, *rx),
                    // A lane of the plug no strand reaches is unpopulated: empty, no leg
                    // (RT-ARCH-1000).
                    (None, None) => continue,
                    _ => {
                        return Err(format!(
                            "cable assembly {id} maps only one position of {}active pair {pair_index} of terminal {}: a lane is wired in both positions or in none",
                            what(index),
                            terminal.id
                        ))
                    }
                };
                if tx.0 != rx.0 {
                    return Err(format!(
                        "cable assembly {id} splits {}active pair {pair_index}{} across terminals {} and {}",
                        what(index),
                        if many { format!(" of terminal {}", terminal.id) } else { String::new() },
                        tx.0,
                        rx.0
                    ));
                }
                let Some(profile) = profiles.get(tx.0) else {
                    // A pigtail or splice end carries the pair onward unterminated.
                    continue;
                };
                let peer_pair = profile.active_pairs.iter().position(|candidate| {
                    let positions = [
                        u16::from(candidate.tx_position),
                        u16::from(candidate.rx_position),
                    ];
                    positions.contains(&tx.1) && positions.contains(&rx.1)
                });
                let Some(peer_pair) = peer_pair else {
                    return Err(format!(
                        "cable assembly {id} maps {}active pair {pair_index}{} onto positions {}:{} and {}:{} that are not one active pair",
                        what(index),
                        if many { format!(" of terminal {}", terminal.id) } else { String::new() },
                        tx.0, tx.1, rx.0, rx.1
                    ));
                };
                carried.insert((terminal.id.as_str(), pair_index));
                carried.insert((tx.0, peer_pair));
                legs.push(AssemblyLeg {
                    assembly: id.clone(),
                    from_terminal: terminal.id.clone(),
                    from_pair: pair_index,
                    to_terminal: tx.0.to_owned(),
                    to_pair: peer_pair,
                    crossed: u16::from(profile.active_pairs[peer_pair].rx_position) == tx.1,
                });
            }
        }
        // Every other active pair of a connectorized terminal must be carried
        // by exactly one leg, or touch no active position at all (passive).
        let active = |terminal: &str, position: u16| {
            profiles.get(terminal).is_some_and(|profile| {
                profile.active_pairs.iter().any(|candidate| {
                    u16::from(candidate.tx_position) == position
                        || u16::from(candidate.rx_position) == position
                })
            })
        };
        for (index, terminal) in self.terminals.iter().enumerate() {
            if !many && index == 0 {
                continue;
            }
            let Some(profile) = profiles.get(terminal.id.as_str()) else {
                continue;
            };
            for (pair_index, pair) in profile.active_pairs.iter().enumerate() {
                if carried.contains(&(terminal.id.as_str(), pair_index)) {
                    continue;
                }
                let tx = peers[&(terminal.id.as_str(), u16::from(pair.tx_position))];
                let rx = peers[&(terminal.id.as_str(), u16::from(pair.rx_position))];
                if active(tx.0, tx.1) || active(rx.0, rx.1) {
                    return Err(format!(
                        "cable assembly {id} terminal {} active pair {pair_index} receives a split {}active pair",
                        terminal.id,
                        if many { "" } else { "common " }
                    ));
                }
            }
        }
        if electrical {
            self.check_sourced_groupings(&legs)?;
        }
        Ok(legs)
    }
}

/// One assembly hop of a multi-segment leg: the leg enters the
/// assembly at a connection endpoint and leaves it at a panel face port, where
/// the binary remainder of the path continues through panel crossings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssemblyHop {
    pub assembly: String,
    /// Position of the assembly in the connection's segment list: first or last.
    pub segment_index: usize,
    /// The connection endpoint the hop joins.
    pub endpoint: String,
    /// The panel face lane port where the hop hands over.
    pub panel_port: String,
    /// Physical face from the mated terminal, distinct from its logical lane.
    pub panel_face: String,
    /// Index in the complete declared face, never the populated-leg sequence.
    pub panel_lane: u32,
    /// The lanes of the complete declared face (RT-ARCH-1004): the remainder of the path starts
    /// on a face of this many lanes.
    pub panel_lanes: u32,
    /// The assembly's authored length.
    pub length: crate::length::Length,
}

/// Validate every assembly of `fabric` against the supplied connector catalog,
/// existing binary cables, occupancy and the logical legs that list it.
pub fn validate_cable_assemblies(
    fabric: &FabricDef,
    catalog: &CheckedConnectorCatalog,
) -> Result<(), String> {
    assembly_hops(fabric, catalog).map(|_| ())
}

/// RT-ARCH-341 / RT-ARCH-361: the one engine-free admission check that
/// materialization and trust run. It never selects a connector catalog
/// itself; the caller passes the checked catalog capability it holds.
///
/// With a catalog it is [`validate_cable_assemblies`]. Without one (a caller
/// that holds no catalog capability, such as `materialize` or the trust root)
/// it proves every catalog-independent rule: exact shape and strand bijection,
/// identities, occupancy, membership, member media, and the listing, medium
/// and member count of every leg. Only the active-pair proof of a strand-map
/// assembly's legs needs connector geometry; that proof is left to the caller
/// that holds the catalog (the native producer and the engine route pass).
pub fn validate_fabric_cable_assemblies(
    fabric: &FabricDef,
    catalog: Option<&CheckedConnectorCatalog>,
) -> Result<(), String> {
    checked_assembly_hops(fabric, catalog).map(|_| ())
}

/// Validate every assembly and return the assembly hops of each multi-segment
/// leg, keyed by connection index.
///
/// A connection lists an assembly exactly when the assembly carries it:
///
/// - Direct leg: the assembly is the only segment, and the leg joins two lane
///   ports that the strand map connects through one carried active pair. The
///   leg repeats the assembly medium and length.
/// - Hop: the assembly is the first or last of several segments. Its
///   carried pair joins the connection endpoint to a panel face lane port, and
///   the binary remainder is proven by the connector-backed route tracer, which
///   also checks the exact total length.
/// - Membership: the connection lists exactly one binary member
///   segment of the assembly, and every connection over a member lists its
///   assembly.
pub fn assembly_hops(
    fabric: &FabricDef,
    catalog: &CheckedConnectorCatalog,
) -> Result<BTreeMap<usize, Vec<AssemblyHop>>, String> {
    checked_assembly_hops(fabric, Some(catalog))
}

/// [`assembly_hops`], or without a catalog every catalog-independent rule
/// (see [`validate_fabric_cable_assemblies`]).
fn checked_assembly_hops(
    fabric: &FabricDef,
    catalog: Option<&CheckedConnectorCatalog>,
) -> Result<BTreeMap<usize, Vec<AssemblyHop>>, String> {
    let mut hops = BTreeMap::new();
    if fabric.cable_assemblies.is_empty() {
        return Ok(hops);
    }
    let mut binary = BTreeSet::new();
    let mut binary_ends = BTreeMap::<&str, usize>::new();
    let mut mated_ports = BTreeSet::new();
    // The media of the connectors of each authored binary cable, in connector order.
    let mut segment_media = BTreeMap::<&str, Vec<CableMedium>>::new();
    for connector in &fabric.connectors {
        crate::scan_visits::visit(crate::scan_visits::Scan::AssemblyConnectorRows);
        if let Some(cable) = connector.authored_cable_id.as_deref() {
            binary.insert(cable);
            *binary_ends.entry(cable).or_default() += 1;
            segment_media
                .entry(cable)
                .or_default()
                .extend(connector.medium);
        }
        if let Some(key) = connector.mate_key.as_deref() {
            binary.insert(key);
            mated_ports.extend(connector.bind_port.as_deref());
        }
    }
    let mut panel_ports = BTreeMap::<&str, &str>::new();
    for panel in &fabric.panels {
        let schedule = panel.wiring.as_ref().and_then(|w| w.schedule());
        for (front, ports) in [(true, &panel.front_ports), (false, &panel.back_ports)] {
            for (position, port) in ports.iter().flatten().enumerate() {
                let connector = if let Some(segments) = schedule {
                    let position =
                        u32::try_from(position).map_err(|_| "panel face index exceeds u32")?;
                    let segment = if front {
                        segments
                            .iter()
                            .find(|segment| segment.front_position == position)
                    } else {
                        crate::schema::schedule_segment_for_back(segments, position)
                    }
                    .ok_or_else(|| format!("panel {} schedule omits face {port}", panel.id))?;
                    if front {
                        segment.front_connector.as_str()
                    } else {
                        segment.back_connector.as_str()
                    }
                } else if front {
                    panel
                        .front_connector
                        .as_deref()
                        .unwrap_or(&panel.connector_type)
                } else {
                    panel
                        .back_connector
                        .as_deref()
                        .unwrap_or(&panel.connector_type)
                };
                panel_ports.insert(port.as_str(), connector);
            }
        }
    }
    let mut ids = BTreeSet::new();
    let mut bound = BTreeSet::new();
    let mut owner_of_member = BTreeMap::<&str, &str>::new();
    let mut legs_by_assembly = BTreeMap::new();
    for assembly in &fabric.cable_assemblies {
        let id = assembly.id.as_str();
        let legs = match catalog {
            Some(catalog) => Some(assembly.active_legs(catalog)?),
            None => {
                assembly.validate_shape()?;
                None
            }
        };
        if !ids.insert(id) {
            return Err(format!("duplicate cable assembly identity {id}"));
        }
        if binary.contains(id) {
            return Err(format!(
                "cable assembly {id} reuses a binary cable identity or mate key"
            ));
        }
        for terminal in &assembly.terminals {
            if let AssemblyTermination::Mated { bind_port, .. } = &terminal.termination {
                if mated_ports.contains(bind_port.as_str()) || !bound.insert(bind_port.as_str()) {
                    return Err(format!(
                        "cable assembly {id} terminal {} occupies already mated face {bind_port}",
                        terminal.id
                    ));
                }
            }
            if let AssemblyTermination::Spliced { segment_cable_id } = &terminal.termination {
                if !binary.contains(segment_cable_id.as_str()) {
                    return Err(format!(
                        "cable assembly {id} terminal {} splices to unknown binary segment {segment_cable_id}",
                        terminal.id
                    ));
                }
            }
        }
        for member in &assembly.members {
            let segment = member.segment_cable_id.as_str();
            if binary_ends.get(segment) != Some(&2) {
                return Err(format!(
                    "cable assembly {id} member {segment} is not one binary cable with exactly two connector ends"
                ));
            }
            if let Some(medium) = segment_media.get(segment).and_then(|media| {
                media
                    .iter()
                    .copied()
                    .find(|medium| *medium != assembly.medium)
            }) {
                return Err(format!(
                    "cable assembly {id} member {segment} has medium {medium:?}, not the assembly medium {:?}",
                    assembly.medium
                ));
            }
            if let Some(previous) = owner_of_member.insert(segment, id) {
                return Err(format!(
                    "binary segment {segment} is a member of both cable assemblies {previous} and {id}"
                ));
            }
        }
        legs_by_assembly.insert(id, (assembly, legs));
    }
    let mut used = BTreeSet::new();
    for (connection_index, connection) in fabric.connections.iter().enumerate() {
        let segments = &connection.segment_cable_ids;
        for segment in segments {
            if let Some(owner) = owner_of_member.get(segment.as_str()) {
                if !segments.iter().any(|s| s == owner) {
                    return Err(format!(
                        "connection {} -> {} over member {segment} of cable assembly {owner} does not list the assembly",
                        connection.src_path, connection.dst_path
                    ));
                }
            }
        }
        let listed: Vec<(usize, &str)> = segments
            .iter()
            .enumerate()
            .filter(|(_, segment)| legs_by_assembly.contains_key(segment.as_str()))
            .map(|(index, segment)| (index, segment.as_str()))
            .collect();
        let distinct: BTreeSet<&str> = listed.iter().map(|(_, id)| *id).collect();
        if distinct.len() != listed.len() {
            return Err(format!(
                "connection {} -> {} lists one cable assembly more than once",
                connection.src_path, connection.dst_path
            ));
        }
        for (position, id) in listed {
            let (assembly, legs) = &legs_by_assembly[id];
            if connection.medium != assembly.medium {
                return Err(format!(
                    "leg {} -> {} contradicts cable assembly {id} medium, length or two-strand active pair",
                    connection.src_path, connection.dst_path
                ));
            }
            if !assembly.members.is_empty() {
                let carried = segments
                    .iter()
                    .filter(|s| owner_of_member.get(s.as_str()) == Some(&id))
                    .count();
                if carried != 1 {
                    return Err(format!(
                        "connection {} -> {} lists cable assembly {id} but {carried} of its member segments; exactly one is required",
                        connection.src_path, connection.dst_path
                    ));
                }
                continue;
            }
            let Some(legs) = legs else {
                continue; // Active-pair proof needs the caller's catalog.
            };
            let lane = |port: &str| -> Option<(&str, usize)> {
                assembly
                    .terminals
                    .iter()
                    .find_map(|terminal| match &terminal.termination {
                        AssemblyTermination::Mated { lane_ports, .. } => lane_ports
                            .iter()
                            .position(|p| p == port)
                            .map(|pair| (terminal.id.as_str(), pair)),
                        _ => None,
                    })
            };
            let lane_port = |(terminal, pair): (&str, usize)| -> Option<&str> {
                assembly
                    .terminals
                    .iter()
                    .find(|t| t.id == terminal)
                    .and_then(|t| match &t.termination {
                        AssemblyTermination::Mated { lane_ports, .. } => {
                            lane_ports.get(pair).map(String::as_str)
                        }
                        _ => None,
                    })
            };
            let carried = |end: (&str, usize)| -> Option<(&str, usize)> {
                legs.iter().find_map(|leg| {
                    let from = (leg.from_terminal.as_str(), leg.from_pair);
                    let to = (leg.to_terminal.as_str(), leg.to_pair);
                    if from == end {
                        Some(to)
                    } else if to == end {
                        Some(from)
                    } else {
                        None
                    }
                })
            };
            let (near, far) = if segments.len() == 1 {
                if assembly
                    .length_nm
                    .is_some_and(|length| connection.length_nm != Some(length))
                {
                    return Err(format!(
                        "leg {} -> {} contradicts cable assembly {id} medium, length or two-strand active pair",
                        connection.src_path, connection.dst_path
                    ));
                }
                let (Some(src), Some(dst)) =
                    (lane(&connection.src_path), lane(&connection.dst_path))
                else {
                    return Err(format!(
                        "leg {} -> {} does not join two mated lane ports of cable assembly {id}",
                        connection.src_path, connection.dst_path
                    ));
                };
                if carried(src) != Some(dst) {
                    return Err(format!(
                        "leg {} -> {} is not an active pair carried by cable assembly {id}",
                        connection.src_path, connection.dst_path
                    ));
                }
                (src, dst)
            } else {
                let endpoint = if position == 0 {
                    &connection.src_path
                } else if position + 1 == segments.len() {
                    &connection.dst_path
                } else {
                    return Err(format!(
                        "cable assembly {id} must be the first or last segment of multi-segment leg {} -> {}",
                        connection.src_path, connection.dst_path
                    ));
                };
                let Some(near) = lane(endpoint) else {
                    return Err(format!(
                        "multi-segment leg {} -> {} does not enter cable assembly {id} at a mated lane port",
                        connection.src_path, connection.dst_path
                    ));
                };
                let Some(far) = carried(near) else {
                    return Err(format!(
                        "multi-segment leg {} -> {} enters cable assembly {id} at a lane its strand map does not carry",
                        connection.src_path, connection.dst_path
                    ));
                };
                let panel_port = lane_port(far).ok_or_else(|| {
                    format!(
                        "multi-segment leg {} -> {} leaves cable assembly {id} at an unmated lane",
                        connection.src_path, connection.dst_path
                    )
                })?;
                let terminal = assembly
                    .terminals
                    .iter()
                    .find(|t| t.id == far.0)
                    .ok_or_else(|| format!("cable assembly {id} handover terminal is absent"))?;
                let AssemblyTermination::Mated {
                    bind_port: panel_face,
                    lane_ports,
                } = &terminal.termination
                else {
                    return Err(format!(
                        "cable assembly {id} handover terminal is not mated"
                    ));
                };
                if !panel_ports.contains_key(panel_face.as_str()) {
                    return Err(format!(
                        "multi-segment leg {} -> {} leaves cable assembly {id} at {panel_port}, which is not a panel face port",
                        connection.src_path, connection.dst_path
                    ));
                }
                if terminal.connector_type.as_deref()
                    != panel_ports.get(panel_face.as_str()).copied()
                {
                    return Err(format!("cable assembly {id} handover connector disagrees with panel face {panel_face}"));
                }
                // active_legs already validates the complete ordered lane list
                // against the terminal profile; far.1 is its original pair index.
                if lane_ports.get(far.1).map(String::as_str) != Some(panel_port) {
                    return Err(format!("cable assembly {id} handover lane is inconsistent"));
                }
                let panel_lane = u32::try_from(far.1)
                    .map_err(|_| format!("cable assembly {id} handover lane exceeds u32"))?;
                let length = assembly.length_nm.ok_or_else(|| {
                    format!(
                        "multi-segment leg through cable assembly {id} needs its authored length"
                    )
                })?;
                // An unknown total (RT-ARCH-794) cannot contradict it.
                if connection.length_nm.is_some_and(|total| length > total) {
                    return Err(format!(
                        "multi-segment leg {} -> {} is shorter than its cable assembly {id}",
                        connection.src_path, connection.dst_path
                    ));
                }
                hops.entry(connection_index)
                    .or_insert_with(Vec::new)
                    .push(AssemblyHop {
                        assembly: id.to_owned(),
                        segment_index: position,
                        endpoint: endpoint.clone(),
                        panel_port: panel_port.to_owned(),
                        panel_face: panel_face.clone(),
                        panel_lane,
                        panel_lanes: u32::try_from(lane_ports.len()).map_err(|_| {
                            format!("cable assembly {id} handover face exceeds u32")
                        })?,
                        length,
                    });
                (near, far)
            };
            // RT-ARCH-968: a leg's strands are the lane positions of the branch it lands on.
            let landed = [near.0, far.0].into_iter().find_map(|terminal| {
                assembly
                    .terminals
                    .iter()
                    .find(|t| t.id == terminal && t.role == AssemblyTerminalRole::Branch)
            });
            // A missing fact refuses: no earlier check keeps a leg of a merge or many-to-many
            // assembly from reaching here, and its strands are no branch's.
            let Some(landed) = landed else {
                return Err(format!(
                    "leg {} -> {} lands on no branch terminal of cable assembly {id}",
                    connection.src_path, connection.dst_path
                ));
            };
            if connection.positions != landed.leg_strands() {
                return Err(format!(
                    "leg {} -> {} contradicts cable assembly {id} medium, length or two-strand active pair",
                    connection.src_path, connection.dst_path
                ));
            }
            if !used.insert((id, near)) || !used.insert((id, far)) {
                return Err(format!(
                    "cable assembly {id} lane port is used by more than one leg"
                ));
            }
        }
    }
    Ok(hops)
}

#[cfg(test)]
mod scan_regression {
    use super::*;

    /// A membership assembly of `members` binary segments, each with two connectors.
    fn fabric_with_members(members: usize, connector_medium: &str) -> FabricDef {
        let mut fabric = FabricDef::new("t");
        for member in 0..members {
            for end in ["a", "b"] {
                fabric.connectors.push(
                    serde_json::from_value(serde_json::json!({
                        "authored_cable_id": format!("s{member:05}"),
                        "id": format!("s{member:05}{end}"), "connector_type": "Mpo8",
                        "bind_port": null, "position": null,
                        "mate_key": format!("s{member:05}"), "bundle_name": null,
                        "label": null, "label_positions": null, "length_m": null,
                        "part": null, "medium": connector_medium
                    }))
                    .unwrap(),
                );
            }
        }
        let terminal = |id: &str| {
            serde_json::json!({
                "id": id, "role": "peer", "positions": members,
                "termination": {"state": "grouped"}
            })
        };
        fabric.cable_assemblies.push(
            serde_json::from_value(serde_json::json!({
                "schema_version": 1, "id": "asm", "medium": "fiber",
                "terminals": [terminal("t0"), terminal("t1")], "strands": [],
                "members": (0..members).map(|m| serde_json::json!({
                    "segment_cable_id": format!("s{m:05}"), "a_terminal": "t0", "b_terminal": "t1"
                })).collect::<Vec<_>>()
            }))
            .unwrap(),
        );
        fabric
    }

    /// RT-ARCH-760: comparing two assemblies does not serialize their parts.
    #[test]
    fn assemblies_compare_without_allocating() {
        use crate::alloc_count::allocations_during;
        let fabric = fabric_with_members(20, "fiber");
        let mut assembly = fabric.cable_assemblies[0].clone();
        assembly.part = Some(
            serde_json::from_value(serde_json::json!({
                "manufacturer": "m", "part_number": "p", "sku": null, "vendor": null,
                "model": null, "description": null, "uom": "ea", "qty": 1,
                "tags": ["a", "b"], "unit_price": 1.5, "currency": "USD"
            }))
            .unwrap(),
        );
        let same = assembly.clone();
        let (equal, allocations) = allocations_during(|| assembly == same);
        assert!(equal);
        assert_eq!(
            allocations, 0,
            "{allocations} allocations for one comparison"
        );
        let mut other = same.clone();
        other.part.as_mut().unwrap().unit_price = Some(2.5);
        assert!(assembly != other);
        other = same.clone();
        other.part = None;
        assert!(assembly != other);
        other = same;
        other.part.as_mut().unwrap().tags.push("c".into());
        assert!(assembly != other);
    }

    /// RT-ARCH-760: the member media are read from one index of the connectors, not by a scan
    /// of every connector per member.
    #[test]
    fn member_media_are_checked_against_one_index_of_the_connectors() {
        use crate::scan_visits::{take, Scan};
        const MEMBERS: usize = 150;
        let fabric = fabric_with_members(MEMBERS, "fiber");
        take(Scan::AssemblyConnectorRows);
        checked_assembly_hops(&fabric, None).expect("a valid membership assembly");
        let visits = take(Scan::AssemblyConnectorRows);
        assert!(
            visits <= fabric.connectors.len(),
            "{visits} connector visits for {MEMBERS} members over {} connectors",
            fabric.connectors.len()
        );
        let error = checked_assembly_hops(&fabric_with_members(3, "copper"), None).unwrap_err();
        assert!(error.contains("has medium Copper"), "{error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_assembly_schema_is_1_and_any_other_is_rejected_with_the_common_message() {
        assert_eq!(CABLE_ASSEMBLY_SCHEMA_VERSION, 1);
        let assembly = |schema_version| CableAssemblyDef {
            schema_version,
            id: "asm".into(),
            part: None,
            medium: CableMedium::Fiber,
            length_nm: None,
            terminals: Vec::new(),
            strands: Vec::new(),
            members: Vec::new(),
        };
        let error = assembly(CABLE_ASSEMBLY_SCHEMA_VERSION)
            .validate_shape()
            .unwrap_err();
        assert!(!error.contains("unsupported"), "{error}");
        for other in [0, 2, 3] {
            assert_eq!(
                assembly(other).validate_shape().unwrap_err(),
                format!(
                    "cable assembly asm: unsupported cable assembly schema format: found {other}, \
                     accepted 1"
                )
            );
        }
    }
}

#[cfg(test)]
mod copper_on_authored_connectors {
    //! RT-ARCH-955: a copper assembly takes its connector profiles from the design's checked
    //! catalog, which knows whether an authored entry is electrical.
    use super::*;
    use crate::authored_connectors::{
        design_connector_catalog, AuthoredConnector, AuthoredConnectorKind,
    };
    use crate::connector_geometry::{ActiveTxRxPair, CheckedConnectorCatalog};

    /// `pairs` adjacent transmit/receive pairs over `2 * pairs` positions.
    fn authored(id: &str, kind: AuthoredConnectorKind, pairs: u8) -> AuthoredConnector {
        AuthoredConnector {
            id: id.into(),
            kind,
            positions: 2 * pairs,
            active_pairs: (0..pairs)
                .map(|pair| ActiveTxRxPair {
                    tx_position: 2 * pair,
                    rx_position: 2 * pair + 1,
                })
                .collect(),
            mates_with: vec![],
            contacts: vec![],
            mated_pair_loss: None,
        }
    }

    fn catalog(entries: &[AuthoredConnector]) -> CheckedConnectorCatalog {
        design_connector_catalog(entries).expect("the authored entries are admitted")
    }

    /// A copper fanout: a common end of `common` (four positions) whose first pair runs to
    /// one `branch` end and whose second pair to another (two positions each), all unmated.
    fn copper_assembly(common: &str, branch: &str) -> CableAssemblyDef {
        let terminal = |id: &str, role, name: &str, positions| CableAssemblyTerminal {
            id: id.into(),
            role,
            connector_type: Some(name.into()),
            positions,
            termination: AssemblyTermination::Unmated {},
        };
        let strand = |from: u16, to: &str, position: u16| AssemblyStrand {
            a: AssemblyPosition {
                terminal: "t0".into(),
                position: from,
            },
            b: AssemblyPosition {
                terminal: to.into(),
                position,
            },
        };
        CableAssemblyDef {
            schema_version: CABLE_ASSEMBLY_SCHEMA_VERSION,
            id: "harness".into(),
            part: None,
            medium: CableMedium::Copper,
            length_nm: None,
            terminals: vec![
                terminal("t0", AssemblyTerminalRole::Common, common, 4),
                terminal("t1", AssemblyTerminalRole::Branch, branch, 2),
                terminal("t2", AssemblyTerminalRole::Branch, branch, 2),
            ],
            strands: vec![
                strand(0, "t1", 0),
                strand(1, "t1", 1),
                strand(2, "t2", 0),
                strand(3, "t2", 1),
            ],
            members: Vec::new(),
        }
    }

    fn gap(name: &str) -> String {
        format!(
            "cable assembly harness terminal t0: electrical connector {name} has no sourced \
             contact catalog entry (citation gap)"
        )
    }

    #[test]
    fn a_copper_assembly_on_an_authored_electrical_entry_has_its_legs() {
        let catalog = catalog(&[
            authored("Header4", AuthoredConnectorKind::Electrical, 2),
            authored("Header2", AuthoredConnectorKind::Electrical, 1),
        ]);
        let legs = copper_assembly("Header4", "Header2")
            .active_legs(&catalog)
            .expect("an authored electrical entry carries copper");
        let ends: Vec<_> = legs
            .iter()
            .map(|leg| (leg.from_terminal.as_str(), leg.to_terminal.as_str()))
            .collect();
        assert_eq!(ends, [("t0", "t1"), ("t0", "t2")]);
    }

    #[test]
    fn a_copper_assembly_on_an_authored_optical_entry_fails_with_the_citation_gap() {
        let catalog = catalog(&[
            authored("Ferrule4", AuthoredConnectorKind::Optical, 2),
            authored("Header2", AuthoredConnectorKind::Electrical, 1),
        ]);
        let error = copper_assembly("Ferrule4", "Header2")
            .active_legs(&catalog)
            .expect_err("an authored optical entry is not a copper connector");
        assert!(error.starts_with(&gap("Ferrule4")), "{error}");
    }

    #[test]
    fn a_stored_model_whose_copper_assembly_ends_on_an_authored_optical_entry_fails_reload() {
        let catalog = catalog(&[
            authored("Ferrule4", AuthoredConnectorKind::Optical, 2),
            authored("Header2", AuthoredConnectorKind::Electrical, 1),
        ]);
        let mut fabric = FabricDef::new("t");
        fabric
            .cable_assemblies
            .push(copper_assembly("Ferrule4", "Header2"));
        let error = validate_fabric_cable_assemblies(&fabric, Some(&catalog))
            .expect_err("reload refuses copper on an optical connector");
        assert!(error.contains(&gap("Ferrule4")), "{error}");
    }

    #[test]
    fn a_stored_model_whose_copper_assembly_ends_on_an_authored_electrical_entry_reloads() {
        let catalog = catalog(&[
            authored("Header4", AuthoredConnectorKind::Electrical, 2),
            authored("Header2", AuthoredConnectorKind::Electrical, 1),
        ]);
        let mut fabric = FabricDef::new("t");
        fabric
            .cable_assemblies
            .push(copper_assembly("Header4", "Header2"));
        validate_fabric_cable_assemblies(&fabric, Some(&catalog)).expect("reloads");
    }

    #[test]
    fn an_unknown_copper_connector_fails_by_name_in_active_legs() {
        let catalog = catalog(&[authored("Header2", AuthoredConnectorKind::Electrical, 1)]);
        let error = copper_assembly("NoSuchCopper", "Header2")
            .active_legs(&catalog)
            .unwrap_err();
        assert!(error.starts_with(&gap("NoSuchCopper")), "{error}");
        // A built-in optical connector is no copper connector either.
        let error = copper_assembly("Mpo8", "Header2")
            .active_legs(&catalog)
            .unwrap_err();
        assert!(error.starts_with(&gap("Mpo8")), "{error}");
    }
}
