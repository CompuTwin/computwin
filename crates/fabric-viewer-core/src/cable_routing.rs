/// Authoritative parent kind resolved from the materialized device/panel registries.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CableEndpointType {
    Device = 0,
    Panel = 1,
    Unknown = u8::MAX,
}

impl From<u8> for CableEndpointType {
    fn from(value: u8) -> Self {
        match value {
            0 => Self::Device,
            1 => Self::Panel,
            _ => Self::Unknown,
        }
    }
}

/// Classifies which segment of a structured cable path a cable represents.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CableSegmentType {
    /// Device → panel (short intra-rack patch)
    PatchSrc = 0,
    /// Panel → panel (inter-rack trunk on cable tray)
    Trunk = 1,
    /// Panel → device (short intra-rack patch)
    PatchDst = 2,
    /// Device → device cable, with no structured panel segment.
    Direct = 3,
    /// The endpoint metadata does not establish a structured segment type.
    Unknown = u8::MAX,
}

impl TryFrom<u8> for CableSegmentType {
    type Error = u8;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::PatchSrc),
            1 => Ok(Self::Trunk),
            2 => Ok(Self::PatchDst),
            3 => Ok(Self::Direct),
            u8::MAX => Ok(Self::Unknown),
            other => Err(other),
        }
    }
}

/// Classify a cable from authoritative endpoint parent types.
///
/// Classification rules (in priority order):
/// 1. (panel, panel) → Trunk
/// 2. (device, panel) → PatchSrc
/// 3. (panel, device) → PatchDst
/// 4. (device, device) → Direct
/// 5. Any unresolved pair → Unknown
pub fn classify_cable(
    parent_type_a: CableEndpointType,
    parent_type_b: CableEndpointType,
) -> CableSegmentType {
    match (parent_type_a, parent_type_b) {
        (CableEndpointType::Panel, CableEndpointType::Panel) => CableSegmentType::Trunk,
        (CableEndpointType::Device, CableEndpointType::Panel) => CableSegmentType::PatchSrc,
        (CableEndpointType::Panel, CableEndpointType::Device) => CableSegmentType::PatchDst,
        (CableEndpointType::Device, CableEndpointType::Device) => CableSegmentType::Direct,
        _ => CableSegmentType::Unknown,
    }
}

/// Compute a deterministic, endpoint-order-independent inter-row crossing.
///
/// Row identities are exact authored evidence. For different rows, the crossing
/// is centered in their overlapping X extent; disjoint extents use the midpoint
/// of the nearest edges. Missing row evidence and same-row routes return `NaN`
/// as an intentional absence. Contradictory or non-finite extents also return
/// `NaN`; a caller with two distinct exact rows must reject that geometry.
pub fn compute_cross_connect_x(
    row_a: Option<&str>,
    min_a: f32,
    max_a: f32,
    row_b: Option<&str>,
    min_b: f32,
    max_b: f32,
) -> f32 {
    let (Some(row_a), Some(row_b)) = (row_a, row_b) else {
        return f32::NAN;
    };
    if row_a == row_b
        || ![min_a, max_a, min_b, max_b]
            .iter()
            .all(|value| value.is_finite())
        || min_a > max_a
        || min_b > max_b
    {
        return f32::NAN;
    }
    let overlap_min = min_a.max(min_b);
    let overlap_max = max_a.min(max_b);
    if overlap_min <= overlap_max {
        overlap_min + (overlap_max - overlap_min) / 2.0
    } else if max_a < min_b {
        max_a + (min_b - max_a) / 2.0
    } else {
        max_b + (min_a - max_b) / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_panel_panel_is_trunk() {
        assert_eq!(
            classify_cable(CableEndpointType::Panel, CableEndpointType::Panel),
            CableSegmentType::Trunk
        );
    }

    #[test]
    fn classify_device_panel_is_patch_src() {
        assert_eq!(
            classify_cable(CableEndpointType::Device, CableEndpointType::Panel),
            CableSegmentType::PatchSrc
        );
    }

    #[test]
    fn classify_panel_device_is_patch_dst() {
        assert_eq!(
            classify_cable(CableEndpointType::Panel, CableEndpointType::Device),
            CableSegmentType::PatchDst
        );
    }

    #[test]
    fn classify_unknown_endpoints_does_not_invent_a_trunk() {
        assert_eq!(
            classify_cable(CableEndpointType::Unknown, CableEndpointType::Unknown),
            CableSegmentType::Unknown
        );
    }

    #[test]
    fn unrecognized_parent_code_fails_closed() {
        assert_eq!(CableEndpointType::from(42), CableEndpointType::Unknown);
    }

    #[test]
    fn classify_device_device_is_direct_segment() {
        assert_eq!(
            classify_cable(CableEndpointType::Device, CableEndpointType::Device),
            CableSegmentType::Direct
        );
    }

    #[test]
    fn exact_same_row_returns_nan() {
        let result = compute_cross_connect_x(Some("row-a"), 0.0, 2.0, Some("row-a"), 4.0, 6.0);
        assert!(
            result.is_nan(),
            "expected NaN for same-row cable, got {result}"
        );
    }

    #[test]
    fn exact_different_rows_use_symmetric_extents() {
        let forward = compute_cross_connect_x(Some("row-a"), 0.0, 4.0, Some("row-b"), 2.0, 6.0);
        let reverse = compute_cross_connect_x(Some("row-b"), 2.0, 6.0, Some("row-a"), 0.0, 4.0);
        assert!((forward - 3.0).abs() < 1e-5);
        assert_eq!(forward, reverse, "A/B reversal must not change routing");
    }

    #[test]
    fn missing_row_evidence_returns_an_unavailable_crossing() {
        assert!(compute_cross_connect_x(None, 0.0, 1.0, Some("row-b"), 0.0, 1.0).is_nan());
        assert!(compute_cross_connect_x(Some("row-a"), 0.0, 1.0, None, 0.0, 1.0).is_nan());
    }

    #[test]
    fn non_finite_source_position_fails_closed() {
        assert!(
            compute_cross_connect_x(Some("row-a"), f32::NAN, 1.0, Some("row-b"), 0.0, 1.0,)
                .is_nan()
        );
        assert!(compute_cross_connect_x(
            Some("row-a"),
            0.0,
            f32::INFINITY,
            Some("row-b"),
            0.0,
            1.0,
        )
        .is_nan());
    }
}
