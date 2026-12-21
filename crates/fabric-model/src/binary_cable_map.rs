//! Exact manufactured position continuity for an ordinary two-ended cable.
//! Maps supplement existing connector/cable identities; they create no segments.
use crate::{cable_assembly::AssemblyStrand, connector_id::ConnectorId, CableMedium, FabricDef};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The producer encoding every native system model names in `component_encoding`.
pub const COMPONENT_REFERENCES_ENCODING: &str = "computwin.component-references.v1";
/// The FabricDef root semantics every receipt names.
pub const FABRICDEF_ROOT_SEMANTICS: &str = "computwin.fabricdef-root-semantics.v1";

/// Which binary cable facts a model carries, selected from validated facts, never a caller
/// version hint. It decides which checks run; it never selects a format or encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryCableCapability {
    Absent,
    PositionMapV1,
}

impl BinaryCableCapability {
    /// The producer encoding, the same for every capability.
    pub const fn producer_encoding(self) -> &'static str {
        COMPONENT_REFERENCES_ENCODING
    }
    /// The root semantics, the same for every capability.
    pub const fn root_semantics(self) -> &'static str {
        FABRICDEF_ROOT_SEMANTICS
    }
}

/// Immutable source-part identity and exact oriented physical position map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BinaryCablePositionMap {
    pub schema_version: u32,
    pub specification_id: String,
    pub specification_revision: String,
    pub connector_a: ConnectorId,
    pub connector_b: ConnectorId,
    pub strands: Vec<AssemblyStrand>,
}

/// First admitted profile: every MPO8 position, preserving ordered Tx/Rx pairs.
/// Lane-pair splitting and polarity swaps remain unsupported.
pub fn validate_mpo8_strands(
    strands: &[AssemblyStrand],
    a: &str,
    b: &str,
) -> Result<[usize; 4], String> {
    if a.is_empty() || b.is_empty() || a == b || strands.len() != 8 {
        return Err(
            "binary position map requires two distinct ends and all eight MPO8 positions".into(),
        );
    }
    let mut positions = [None; 8];
    let mut destinations = BTreeSet::new();
    for strand in strands {
        if strand.a.terminal != a
            || strand.b.terminal != b
            || strand.a.position >= 8
            || strand.b.position >= 8
        {
            return Err(
                "binary position map has an unknown end or out-of-range MPO8 position".into(),
            );
        }
        if positions[strand.a.position as usize]
            .replace(strand.b.position)
            .is_some()
            || !destinations.insert(strand.b.position)
        {
            return Err("binary position map repeats a physical position".into());
        }
    }
    let profile = crate::connector_geometry::standard_connector_profile(crate::ConnectorType::Mpo8)
        .ok_or("MPO8 has no standard active-pair profile")?;
    let mut lanes = [0; 4];
    for (lane, pair) in profile.active_pairs.iter().enumerate() {
        let tx = positions[usize::from(pair.tx_position)].ok_or("missing MPO8 position")?;
        let rx = positions[usize::from(pair.rx_position)].ok_or("missing MPO8 position")?;
        lanes[lane] = profile
            .active_pairs
            .iter()
            .position(|candidate| {
                u16::from(candidate.tx_position) == tx && u16::from(candidate.rx_position) == rx
            })
            .ok_or(
                "binary position map splits an active pair or changes unsupported lane polarity",
            )?;
    }
    Ok(lanes)
}

impl BinaryCablePositionMap {
    pub fn validate_shape(&self) -> Result<(), String> {
        crate::format_id::admit_format(
            "binary position map",
            &self.schema_version.to_string(),
            "1",
        )?;
        if self.specification_id.trim().is_empty() || self.specification_revision.trim().is_empty()
        {
            return Err("binary position map requires an exact specification id/revision".into());
        }
        validate_mpo8_strands(
            &self.strands,
            &self.connector_a.to_string(),
            &self.connector_b.to_string(),
        )?;
        if self
            .strands
            .iter()
            .enumerate()
            .any(|(index, strand)| usize::from(strand.a.position) != index)
        {
            return Err(
                "binary position map strands must be canonical ascending end-a positions".into(),
            );
        }
        Ok(())
    }

    /// Map a physical position from either end, inverting only for end b.
    pub fn position_from(&self, from: &ConnectorId, position: u16) -> Result<u16, String> {
        if from == &self.connector_a {
            self.strands
                .iter()
                .find(|s| s.a.position == position)
                .map(|s| s.b.position)
        } else if from == &self.connector_b {
            self.strands
                .iter()
                .find(|s| s.b.position == position)
                .map(|s| s.a.position)
        } else {
            None
        }
        .ok_or_else(|| "binary map traversal names an absent end or position".into())
    }

    /// Map the catalogued ordered active pair through exact physical continuity.
    pub fn lane_from(&self, from: &ConnectorId, lane: usize) -> Result<usize, String> {
        let profile =
            crate::connector_geometry::standard_connector_profile(crate::ConnectorType::Mpo8)
                .ok_or("missing MPO8 profile")?;
        let pair = profile
            .active_pairs
            .get(lane)
            .ok_or("mapped lane is out of range")?;
        let tx = self.position_from(from, pair.tx_position.into())?;
        let rx = self.position_from(from, pair.rx_position.into())?;
        profile
            .active_pairs
            .iter()
            .position(|pair| u16::from(pair.tx_position) == tx && u16::from(pair.rx_position) == rx)
            .ok_or_else(|| "mapped active pair is unsupported".into())
    }
}

pub type BinaryCablePositionMaps = BTreeMap<String, BinaryCablePositionMap>;

thread_local! {
    static VALIDATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times the calling thread has validated binary cable position maps. A reopen or a
/// checked build validates them once and passes the capability on (RT-ARCH-760); a guard reads
/// this before and after.
pub fn validations_started() -> usize {
    VALIDATIONS.with(|count| count.get())
}

/// Validate exact existing binary ownership and capability in linear index time.
pub fn validate_binary_cable_position_maps(
    fabric: &FabricDef,
) -> Result<BinaryCableCapability, String> {
    VALIDATIONS.with(|count| count.set(count.get() + 1));
    if fabric.binary_cable_position_maps.is_empty() {
        return Ok(BinaryCableCapability::Absent);
    }
    let mut connectors = BTreeMap::new();
    let mut mates = BTreeMap::<&str, Vec<&crate::ConnectorDef>>::new();
    let mut owners = BTreeMap::<&str, usize>::new();
    for connector in &fabric.connectors {
        if let Some(owner) = connector.authored_cable_id.as_deref() {
            *owners.entry(owner).or_default() += 1;
        }
        if connectors
            .insert(connector.id.to_string(), connector)
            .is_some()
        {
            return Err("duplicate connector identity in mapped fabric".into());
        }
        if let Some(key) = &connector.mate_key {
            mates.entry(key).or_default().push(connector);
        }
    }
    let mut owned = BTreeSet::new();
    // The first failure reported is that of the owner least by natural path order.
    let mut maps: Vec<(&String, &BinaryCablePositionMap)> =
        fabric.binary_cable_position_maps.iter().collect();
    maps.sort_by(|a, b| crate::path_order::compare_paths(a.0, b.0));
    for (owner, mapping) in maps {
        mapping
            .validate_shape()
            .map_err(|e| format!("binary cable {owner}: {e}"))?;
        let a = connectors
            .get(&mapping.connector_a.to_string())
            .ok_or("binary map end a is missing")?;
        let b = connectors
            .get(&mapping.connector_b.to_string())
            .ok_or("binary map end b is missing")?;
        let key = a
            .mate_key
            .as_deref()
            .ok_or("binary map end a has no mate key")?;
        if owner.trim().is_empty()
            || a.authored_cable_id.as_deref() != Some(owner)
            || b.authored_cable_id.as_deref() != Some(owner)
            || b.mate_key.as_deref() != Some(key)
            || mates[key].len() != 2
            || owners.get(owner.as_str()) != Some(&2)
            || !owned.insert(key)
            || a.connector_type != "Mpo8"
            || b.connector_type != "Mpo8"
            || a.medium != Some(CableMedium::Fiber)
            || b.medium != Some(CableMedium::Fiber)
            || fabric
                .cable_assemblies
                .iter()
                .any(|assembly| assembly.id == *owner)
        {
            return Err(format!(
                "binary cable {owner} map requires exclusive two-ended MPO8 fiber ownership"
            ));
        }
    }
    Ok(BinaryCableCapability::PositionMapV1)
}
