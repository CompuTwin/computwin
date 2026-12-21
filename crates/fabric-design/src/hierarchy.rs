//! Selected native hierarchy order and its authored versus resolution provenance.
use serde::{Deserialize, Serialize};

/// A selected sibling slot is not a physical coordinate or inferred source order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HierarchyOrderDecision {
    pub sibling_order: u32,
    pub provenance: HierarchyOrderProvenance,
}

/// Authored pins refer to the exact normalized constraint obligation identity.
/// Unpinned slots are resolution choices, independently admitted as such.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HierarchyOrderProvenance {
    Authored {
        obligation_id: String,
    },
    /// An empty struct variant, not a unit variant: serde drains every key of
    /// an internally tagged unit variant, so only this form rejects
    /// `{"kind":"selected","x":1}` (RT-ARCH-764). It still serializes as
    /// `{"kind":"selected"}`.
    Selected {},
}
