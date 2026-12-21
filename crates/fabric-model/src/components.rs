//! Component, NIC and rack-elevation definitions shared by structure and native models.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PlaneEndpointUnit {
    /// One CLOS fabric endpoint per breakout connector face (MPO8, etc.).
    #[default]
    Connector,
    /// One CLOS fabric endpoint per electrical lane (tx/rx pair) on the NIC optic.
    Lane,
}

/// Type of a named definition under `components:`.
///
/// Semantics live on the object (`type: nic`, `type: compute`, …) rather than
/// in separate top-level maps. NIC SKUs and trays share one namespace; keys are
/// free names, `type` is the discriminator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentType {
    Compute,
    /// Fabric NIC class (e.g. ConnectX-7). Not placed in elevations; referenced
    /// from compute as `nics: { count: 4, type: mellanox_x8 }`.
    Nic,
    #[serde(rename = "nvswitch")]
    NvSwitch,
    Switch,
    Panel,
    Power,
    Cooling,
    Management,
}

// ============================================================================
// NIC specifications (count + optional type / transceiver)
// ============================================================================

/// How many fabric NICs a compute has, optionally naming a NIC class or optic.
///
/// YAML forms:
/// - `nics: 4` — legacy count only
/// - `nics: { count: 4, type: mellanox_x8 }` — count + `components.mellanox_x8` with `type: nic`
/// - `nics: { count: 4, transceiver: osfp_2xmpo8 }` — count + inline optic
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum NicsField {
    Count(u32),
    Spec(NicCountSpec),
}

/// Structured NIC declaration on a tray / endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NicCountSpec {
    /// Number of physical NICs (fabric plane endpoints).
    pub count: u32,
    /// Named component with `type: nic` (preferred), or legacy `nic_types` entry.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub nic_type: Option<String>,
    /// Inline transceiver when not using a named NIC class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transceiver: Option<String>,
    /// Optional line-rate override in Gbps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_gbps: Option<u32>,
}

impl NicsField {
    pub fn count(&self) -> u32 {
        match self {
            NicsField::Count(n) => *n,
            NicsField::Spec(s) => s.count,
        }
    }

    pub fn nic_type(&self) -> Option<&str> {
        match self {
            NicsField::Count(_) => None,
            NicsField::Spec(s) => s.nic_type.as_deref(),
        }
    }

    pub fn transceiver(&self) -> Option<&str> {
        match self {
            NicsField::Count(_) => None,
            NicsField::Spec(s) => s.transceiver.as_deref(),
        }
    }

    pub fn speed_gbps(&self) -> Option<u32> {
        match self {
            NicsField::Count(_) => None,
            NicsField::Spec(s) => s.speed_gbps,
        }
    }
}

impl From<u32> for NicsField {
    fn from(n: u32) -> Self {
        NicsField::Count(n)
    }
}

/// A component definition — describes a device type that can be placed in a rack elevation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComponentDef {
    #[serde(rename = "type")]
    pub component_type: ComponentType,
    /// Exact physical height in rack units.
    ///
    /// A rack-elevation slot may supply `h` instead, but component type never
    /// implies a physical height.
    #[serde(default)]
    pub height_u: Option<u32>,
    /// Number of GPUs (compute components only).
    #[serde(default)]
    pub gpus: Option<u32>,
    /// Fabric NICs on this compute (count and optional class/optic).
    ///
    /// Prefer `nics: { count: 4, type: mellanox_x8 }` where `mellanox_x8` is a
    /// `components` entry with `type: nic`. Legacy `nics: 4` remains valid.
    #[serde(default)]
    pub nics: Option<NicsField>,
    /// NIC / transceiver line rate in Gbps (compute / nic components).
    /// When omitted, taken from the NIC class or the transceiver's exact
    /// `capacity_bps` (bit/s).
    #[serde(default)]
    pub nic_speed_gbps: Option<u32>,
    /// For `type: nic`: transceiver mounted on this NIC class.
    /// For `type: compute` (legacy): optic on each NIC when not using `nics.type`.
    #[serde(default)]
    pub transceiver: Option<String>,
    /// Legacy flat connector type for NICs when no transceiver is named.
    /// When both are set, every breakout face must match this type.
    #[serde(default)]
    pub connector_type: Option<String>,
}

impl ComponentDef {
    /// Physical NIC count (plane endpoints), if declared.
    pub fn nic_count(&self) -> Option<u32> {
        self.nics.as_ref().map(|n| n.count())
    }
}

// ============================================================================
// Rack elevation definitions
// ============================================================================

/// A slot in a rack elevation — specifies what goes where.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ElevationSlot {
    /// U position (1-indexed). Interpreted relative to the rack elevation's
    /// `top_down` orientation.
    pub u: u32,
    /// Height in rack units. When omitted, inherits an explicitly authored
    /// positive `ComponentDef.height_u` from the referenced component.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<u32>,
    /// Component reference (short form).
    #[serde(alias = "component")]
    pub c: String,
    /// Number of consecutive identical slots starting at `u`, each `h` units tall (default: 1).
    #[serde(default = "default_one_u32")]
    pub n: u32,
}

impl ElevationSlot {
    /// Resolve one exact positive physical height from the slot or its
    /// referenced component. Component type never supplies a default.
    pub fn resolved_height_u(
        &self,
        components: &BTreeMap<String, ComponentDef>,
    ) -> Result<u32, String> {
        let component = components.get(&self.c).ok_or_else(|| {
            format!(
                "unknown component '{}' in elevation slot at U{}",
                self.c, self.u
            )
        })?;
        if component.height_u == Some(0) {
            return Err(format!(
                "component '{}' referenced by elevation slot at U{} must have a positive height_u",
                self.c, self.u
            ));
        }
        match (self.h, component.height_u) {
            (Some(0), _) => Err(format!(
                "elevation slot '{}' at U{} must have a positive h",
                self.c, self.u
            )),
            (Some(slot_height), Some(component_height))
                if slot_height != component_height =>
            {
                Err(format!(
                    "height mismatch: slot at U{} has h={} but component '{}' has height_u={}",
                    self.u, slot_height, self.c, component_height
                ))
            }
            (Some(slot_height), _) => Ok(slot_height),
            (None, Some(component_height)) => Ok(component_height),
            (None, None) => Err(format!(
                "elevation slot '{}' at U{} requires an explicit positive h or referenced component height_u",
                self.c, self.u
            )),
        }
    }
}

/// NVLink configuration for a rack elevation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NvLinkElevation {
    /// Connection pattern.
    pub pattern: NvLinkElevationPattern,
    /// Explicit positive NVLink lanes per GPU-to-NVSwitch pair.
    pub lanes_per_pair: u8,
    /// Explicit positive cable length in meters, expressed in whole centimeters.
    pub cable_length_m: f64,
}

/// Exact, normalized policy facts owned by one NVLink rack elevation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExactNvLinkElevationContract {
    pub pattern: NvLinkElevationPattern,
    pub lanes_per_pair: u8,
    pub cable_length: crate::length::Length,
}

impl NvLinkElevation {
    /// Normalize and validate the authored NVLink policy without rounding.
    pub fn exact_contract(&self) -> Result<ExactNvLinkElevationContract, String> {
        if self.lanes_per_pair == 0 {
            return Err("lanes_per_pair must be positive".into());
        }
        let cable_length = crate::numeric::positive_exact_length(self.cable_length_m)
            .ok_or_else(|| {
                format!(
                    "cable_length_m={} must be finite, positive, and exactly representable in whole nanometers",
                    self.cable_length_m
                )
            })?;
        Ok(ExactNvLinkElevationContract {
            pattern: self.pattern,
            lanes_per_pair: self.lanes_per_pair,
            cable_length,
        })
    }
}

/// NVLink connection pattern for elevations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NvLinkElevationPattern {
    FullBipartite,
}

/// A rack elevation definition — physical layout of a rack with U-slot positions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RackElevationDef {
    /// Total rack units (e.g., 42, 48, 52).
    pub rack_units: u32,
    /// Rack U numbering orientation. When true, U1 is at the rack top and
    /// slots advance downward. When false, U1 is at the rack bottom and slots
    /// advance upward.
    #[serde(default = "default_true")]
    pub top_down: bool,
    /// Slot assignments — what component goes in which U position.
    pub layout: Vec<ElevationSlot>,
    /// NVLink configuration (if rack contains GPU + NVSwitch components).
    #[serde(default)]
    pub nvlink: Option<NvLinkElevation>,
    /// Power consumption per rack in kW (used for max_power_kw scaling constraint).
    #[serde(default)]
    pub power_kw: Option<f64>,
}

impl RackElevationDef {
    /// Validate the elevation layout against component definitions.
    pub fn validate(&self, components: &BTreeMap<String, ComponentDef>) -> Result<(), String> {
        // 1. Check component references exist and are placeable (not bare NIC classes)
        for slot in &self.layout {
            let Some(comp) = components.get(&slot.c) else {
                return Err(format!(
                    "unknown component '{}' in elevation layout",
                    slot.c
                ));
            };
            if comp.component_type == ComponentType::Nic {
                return Err(format!(
                    "component '{}' has type nic and cannot be placed in a rack elevation; \
                     reference it from compute as nics: {{ count, type: '{}' }}",
                    slot.c, slot.c
                ));
            }
        }

        // 2. Consecutive repetitions form one occupied interval. Widen before
        // arithmetic so both a valid u32::MAX endpoint and an invalid span
        // beyond it can be checked without wrapping or expanding repetitions.
        let mut occupied = Vec::new();
        for slot in &self.layout {
            let h = slot.resolved_height_u(components)?;
            if slot.u == 0 {
                return Err(format!(
                    "elevation slot '{}' must start at U1 or above, got U0",
                    slot.c
                ));
            }
            if slot.n == 0 {
                continue;
            }
            let start_u = u64::from(slot.u);
            let end_u = start_u + u64::from(slot.n) * u64::from(h) - 1;
            if end_u > u64::from(self.rack_units) {
                return Err(format!(
                    "slot at U{} (h={}, n={}, end=U{}) exceeds rack capacity of {}U",
                    start_u, h, slot.n, end_u, self.rack_units
                ));
            }
            occupied.push((start_u, end_u, &slot.c));
        }

        // Sort by start_u and check for overlaps
        occupied.sort_by_key(|(start, _, _)| *start);
        for window in occupied.windows(2) {
            let (_, end_a, name_a) = &window[0];
            let (start_b, _, name_b) = &window[1];
            if start_b <= end_a {
                return Err(format!(
                    "slot overlap: '{}' ending at U{} overlaps '{}' starting at U{}",
                    name_a, end_a, name_b, start_b
                ));
            }
        }

        // 3. Fabric uniformity: compute components must have uniform nics/speed/connector
        self.validate_compute_uniformity(components)?;

        // Downstream sizing stores rack GPU and NIC inventories as u32. A
        // physically valid elevation must not certify an overflowing product
        // or sum that would panic in debug builds and wrap in release builds.
        let mut gpus = 0u32;
        let mut nics = 0u32;
        for slot in &self.layout {
            let component = &components[&slot.c];
            if component.component_type != ComponentType::Compute {
                continue;
            }
            for (label, total, per_node) in [
                ("GPU", &mut gpus, component.gpus.unwrap_or(0)),
                ("NIC", &mut nics, component.nic_count().unwrap_or(0)),
            ] {
                *total = slot
                    .n
                    .checked_mul(per_node)
                    .and_then(|count| total.checked_add(count))
                    .ok_or_else(|| {
                        format!(
                            "{} inventory overflow in elevation at component '{}': rack total exceeds u32",
                            label, slot.c
                        )
                    })?;
            }
        }

        Ok(())
    }

    fn validate_compute_uniformity(
        &self,
        components: &BTreeMap<String, ComponentDef>,
    ) -> Result<(), String> {
        let compute_comps: Vec<(&str, &ComponentDef)> = self
            .layout
            .iter()
            .filter_map(|s| {
                components
                    .get(&s.c)
                    .filter(|c| c.component_type == ComponentType::Compute)
                    .map(|c| (s.c.as_str(), c))
            })
            .collect();
        if compute_comps.len() > 1 {
            let (first_name, first) = &compute_comps[0];
            for (name, comp) in &compute_comps[1..] {
                if comp.nic_count() != first.nic_count() {
                    return Err(format!(
                        "non-uniform compute NICs: '{}' has {:?}, '{}' has {:?}",
                        first_name,
                        first.nic_count(),
                        name,
                        comp.nic_count()
                    ));
                }
                if comp.nics.as_ref().and_then(|n| n.nic_type())
                    != first.nics.as_ref().and_then(|n| n.nic_type())
                {
                    return Err(format!(
                        "non-uniform compute NIC type: '{}' has {:?}, '{}' has {:?}",
                        first_name,
                        first.nics.as_ref().and_then(|n| n.nic_type()),
                        name,
                        comp.nics.as_ref().and_then(|n| n.nic_type())
                    ));
                }
                let first_speed = first
                    .nics
                    .as_ref()
                    .and_then(NicsField::speed_gbps)
                    .or(first.nic_speed_gbps);
                let speed = comp
                    .nics
                    .as_ref()
                    .and_then(NicsField::speed_gbps)
                    .or(comp.nic_speed_gbps);
                if speed != first_speed {
                    return Err(format!(
                        "non-uniform compute NIC speed: '{}' has {:?}, '{}' has {:?}",
                        first_name, first_speed, name, speed
                    ));
                }
                if comp.connector_type != first.connector_type {
                    return Err(format!(
                        "non-uniform compute connector: '{}' has {:?}, '{}' has {:?}",
                        first_name, first.connector_type, name, comp.connector_type
                    ));
                }
                let first_transceiver = first
                    .nics
                    .as_ref()
                    .and_then(NicsField::transceiver)
                    .or(first.transceiver.as_deref());
                let transceiver = comp
                    .nics
                    .as_ref()
                    .and_then(NicsField::transceiver)
                    .or(comp.transceiver.as_deref());
                if transceiver != first_transceiver {
                    return Err(format!(
                        "non-uniform compute transceiver: '{}' has {:?}, '{}' has {:?}",
                        first_name, first_transceiver, name, transceiver
                    ));
                }
            }
        }

        Ok(())
    }

    /// Count slots of a given component type.
    pub fn count_slots_of_type(
        &self,
        components: &BTreeMap<String, ComponentDef>,
        comp_type: ComponentType,
    ) -> u32 {
        self.layout
            .iter()
            .filter(|slot| {
                components
                    .get(&slot.c)
                    .map_or(false, |c| c.component_type == comp_type)
            })
            .map(|slot| slot.n)
            .sum()
    }

    /// Return the representative compute component only after proving that the
    /// complete elevation is valid and every compute slot has the same
    /// fabric-facing NIC/optic shape.
    ///
    /// `Ok(None)` means the elevation is valid but contains no compute slots.
    /// Missing component references and mixed compute shapes are errors, never
    /// an invitation for callers to select whichever slot appears first.
    pub fn uniform_compute_component<'a>(
        &self,
        components: &'a BTreeMap<String, ComponentDef>,
    ) -> Result<Option<&'a ComponentDef>, String> {
        self.validate(components)?;
        Ok(self.layout.iter().find_map(|slot| {
            components
                .get(&slot.c)
                .filter(|component| component.component_type == ComponentType::Compute)
        }))
    }

    /// Total GPUs in this rack elevation.
    /// Call [`Self::validate`] first to establish representable inventory bounds.
    pub fn total_gpus(&self, components: &BTreeMap<String, ComponentDef>) -> u32 {
        self.layout
            .iter()
            .filter_map(|slot| {
                let comp = components.get(&slot.c)?;
                if comp.component_type == ComponentType::Compute {
                    Some(slot.n * comp.gpus.unwrap_or(0))
                } else {
                    None
                }
            })
            .sum()
    }

    /// Total external-fabric-facing NICs in this rack elevation.
    /// Call [`Self::validate`] first to establish representable inventory bounds.
    pub fn total_nics(&self, components: &BTreeMap<String, ComponentDef>) -> u32 {
        self.layout
            .iter()
            .filter_map(|slot| {
                let comp = components.get(&slot.c)?;
                if comp.component_type == ComponentType::Compute {
                    Some(slot.n * comp.nic_count().unwrap_or(0))
                } else {
                    None
                }
            })
            .sum()
    }
}

// ============================================================================
// Endpoint intent
// ============================================================================

fn default_one_u32() -> u32 {
    1
}

fn default_true() -> bool {
    true
}

// ============================================================================
// Placement intent
// ============================================================================
