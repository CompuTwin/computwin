//! Topology-neutral exact physical cable facts.
//!
//! Connector stock lengths and positions are authoritative `f64` meters in
//! `FabricDef`, projected from authored exact lengths (RT-ARCH-797). This
//! module inverts those projections exactly to whole nanometers, so reach is
//! integer arithmetic below materialization, routing and verification, and
//! every layer uses the same fail-closed conversion without turning derived
//! reach into authored stock.

use thiserror::Error;

use crate::length::Length;
use crate::{ConnectorDef, PositionDef};

/// Authored connector length evidence cannot represent one exact cable stock
/// length.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum AuthoredCableLengthError {
    #[error(
        "connector '{connector_id}' length_m={length_m} is not finite, positive, and exactly representable in whole nanometers"
    )]
    InvalidConnectorLength { connector_id: String, length_m: f64 },
    #[error(
        "mate-pair connector lengths disagree: '{left_connector_id}' is {left_length}, '{right_connector_id}' is {right_length}"
    )]
    PairLengthMismatch {
        left_connector_id: String,
        left_length: Length,
        right_connector_id: String,
        right_length: Length,
    },
}

/// Interpret one connector's optional authored stock length exactly.
///
/// Absence remains `None`; geometry is deliberately not consulted.
pub fn exact_authored_connector_length(
    connector: &ConnectorDef,
) -> Result<Option<Length>, AuthoredCableLengthError> {
    let Some(length_m) = connector.length_m else {
        return Ok(None);
    };
    crate::numeric::positive_exact_length(length_m)
        .map(Some)
        .ok_or_else(|| AuthoredCableLengthError::InvalidConnectorLength {
            connector_id: connector.id.to_string(),
            length_m,
        })
}

/// Interpret the single optional authored stock length of a connector pair.
///
/// Either endpoint may carry the value. When both do, they must agree
/// exactly. When neither does, absence remains `None`; a geometry-derived
/// minimum reach is a separate fact.
pub fn exact_authored_pair_length(
    left: &ConnectorDef,
    right: &ConnectorDef,
) -> Result<Option<Length>, AuthoredCableLengthError> {
    let left_length = exact_authored_connector_length(left)?;
    let right_length = exact_authored_connector_length(right)?;
    match (left_length, right_length) {
        (Some(left_length), Some(right_length)) if left_length != right_length => {
            Err(AuthoredCableLengthError::PairLengthMismatch {
                left_connector_id: left.id.to_string(),
                left_length,
                right_connector_id: right.id.to_string(),
                right_length,
            })
        }
        (left_length, right_length) => Ok(left_length.or(right_length)),
    }
}

/// One exact endpoint-to-endpoint reach in the materialized physical model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExactCableReach {
    span_nm: u64,
}

impl ExactCableReach {
    /// A reach of the given span, for a caller that carries the span as plain data (the composed
    /// reach row of a design that is not expanded).
    pub fn from_span_nm(span_nm: u64) -> Self {
        Self { span_nm }
    }

    /// Euclidean endpoint span rounded up to a whole nanometer.
    pub fn span(self) -> Length {
        Length::from_nm(self.span_nm)
    }

    /// Shortest positive cable that reaches the exact span. Colocated
    /// endpoints still need a positive cable, so this is at least 1 nm.
    pub fn minimum_reach(self) -> Length {
        Length::from_nm(self.span_nm.max(1))
    }
}

/// A materialized endpoint pair cannot establish one finite cable reach.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CableGeometryError {
    #[error("cable endpoint {endpoint} coordinate {axis} is not finite")]
    NonFiniteCoordinate {
        endpoint: &'static str,
        axis: &'static str,
    },
    #[error("cable endpoint {endpoint} coordinate {axis} is not a whole nanometer")]
    NonNanometerCoordinate {
        endpoint: &'static str,
        axis: &'static str,
    },
    #[error("cable endpoint distance is not finite")]
    NonFiniteDistance,
    #[error("cable endpoint distance is negative")]
    NegativeDistance,
    #[error("cable endpoint distance exceeds the exact nanometer range")]
    ReachOverflow,
}

/// The exact integer nanometer coordinates behind one materialized position.
pub fn exact_position_nm(
    position: &PositionDef,
    endpoint: &'static str,
) -> Result<[i64; 3], CableGeometryError> {
    let mut nm = [0i64; 3];
    for (slot, (axis, coordinate)) in
        nm.iter_mut()
            .zip([("x", position.x), ("y", position.y), ("z", position.z)])
    {
        if !coordinate.is_finite() {
            return Err(CableGeometryError::NonFiniteCoordinate { endpoint, axis });
        }
        *slot = crate::numeric::exact_nanometers(coordinate)
            .ok_or(CableGeometryError::NonNanometerCoordinate { endpoint, axis })?;
    }
    Ok(nm)
}

/// Integer square root rounded up: the smallest `r` with `r * r >= squared`.
pub fn ceil_sqrt(squared: u128) -> u128 {
    let root = squared.isqrt();
    if root * root == squared {
        root
    } else {
        root + 1
    }
}

/// Exact length of one straight segment between nanometer points, rounded up
/// to the next whole nanometer.
pub fn segment_length_nm(a: [i64; 3], b: [i64; 3]) -> u64 {
    let squared: u128 = a
        .iter()
        .zip(b)
        .map(|(a, b)| (i128::from(*a) - i128::from(b)).unsigned_abs().pow(2))
        .sum();
    // Coordinates are bounded by 2^52 nm, so every span fits in u64.
    u64::try_from(ceil_sqrt(squared)).expect("bounded nanometer span")
}

/// The exact reach of a squared straight-line gap in square nanometers: the
/// span is the integer square root rounded up.
pub(crate) fn reach_from_squared_gap_nm(squared_nm: u128) -> ExactCableReach {
    ExactCableReach {
        span_nm: u64::try_from(ceil_sqrt(squared_nm)).expect("bounded nanometer span"),
    }
}

/// Compute one materialized endpoint pair's exact validator reach.
///
/// Coordinates are persisted as `nm / 1e9` meters. The reach inverts that
/// projection exactly, sums the squared nanometer deltas in 128-bit integers
/// and takes an integer square root, so no floating-point subtraction or
/// epsilon is involved. A coordinate that is not a whole nanometer fails
/// closed.
pub fn exact_cable_reach(
    source: &PositionDef,
    destination: &PositionDef,
) -> Result<ExactCableReach, CableGeometryError> {
    let a = exact_position_nm(source, "source")?;
    let b = exact_position_nm(destination, "destination")?;
    Ok(ExactCableReach {
        span_nm: segment_length_nm(a, b),
    })
}

/// Select the shortest positive whole-nanometer cable that reaches a scalar
/// policy distance without rounding it down.
pub fn minimum_reach_for_distance(distance_m: f64) -> Result<Length, CableGeometryError> {
    if !distance_m.is_finite() {
        return Err(CableGeometryError::NonFiniteDistance);
    }
    if distance_m < 0.0 {
        return Err(CableGeometryError::NegativeDistance);
    }
    let scaled = distance_m * 1e9;
    if !scaled.is_finite() || scaled > crate::numeric::MAX_EXACT_NANOMETERS as f64 {
        return Err(CableGeometryError::ReachOverflow);
    }
    let meters = |nm: u64| nm as f64 / 1e9;
    let mut nm = (scaled.floor() as u64).max(1);
    while nm > 1 && meters(nm - 1) >= distance_m {
        nm -= 1;
    }
    while meters(nm) < distance_m {
        nm = nm.checked_add(1).ok_or(CableGeometryError::ReachOverflow)?;
    }
    Ok(Length::from_nm(nm))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connector_id::ConnectorId;

    fn position(x: f64, y: f64, z: f64) -> PositionDef {
        PositionDef { x, y, z }
    }

    fn connector(id: &str, length_m: Option<f64>) -> ConnectorDef {
        ConnectorDef {
            authored_cable_id: None,
            id: ConnectorId::parse(id),
            connector_type: "Mpo8".into(),
            bind_port: None,
            parent: None,
            parent_index: None,
            position: None,
            mate_key: Some("pair".into()),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m,
            part: None,
            medium: None,
        }
    }

    #[test]
    fn authored_pair_length_preserves_absence_and_accepts_one_exact_owner() {
        assert_eq!(
            exact_authored_pair_length(&connector("left", None), &connector("right", None))
                .unwrap(),
            None
        );
        assert_eq!(
            exact_authored_pair_length(&connector("left", Some(1.29)), &connector("right", None),)
                .unwrap(),
            Some(Length::from_cm(129).unwrap())
        );
    }

    #[test]
    fn authored_pair_length_rejects_invalid_or_contradictory_evidence() {
        assert!(matches!(
            exact_authored_pair_length(
                &connector("left", Some(1.000_000_000_1)),
                &connector("right", None),
            ),
            Err(AuthoredCableLengthError::InvalidConnectorLength { .. })
        ));
        assert!(matches!(
            exact_authored_pair_length(
                &connector("left", Some(1.0)),
                &connector("right", Some(2.0)),
            ),
            Err(AuthoredCableLengthError::PairLengthMismatch { .. })
        ));
    }

    #[test]
    fn exact_three_four_five_triangle_spans_five_meters() {
        let reach = exact_cable_reach(&position(0.0, 0.0, 0.0), &position(3.0, 4.0, 0.0))
            .expect("finite exact triangle");
        assert_eq!(reach.span(), Length::from_m(5).unwrap());
        assert_eq!(reach.minimum_reach(), Length::from_m(5).unwrap());
    }

    #[test]
    fn exact_and_just_over_boundaries_are_distinct() {
        let reach = |x: f64| {
            exact_cable_reach(&position(0.0, 0.0, 0.0), &position(x, 0.0, 0.0))
                .unwrap()
                .minimum_reach()
        };
        assert_eq!(reach(1.0), Length::from_m(1).unwrap());
        assert_eq!(reach(1.001), Length::from_mm(1001).unwrap());
        // RT-ARCH-797: sub-millimeter spans are exact, not rounded to a centimeter.
        assert_eq!(reach(0.04002), Length::parse("40.02 mm").unwrap());
        assert_eq!(reach(0.012_837_5), Length::parse("12.8375 mm").unwrap());
    }

    #[test]
    fn scalar_policy_distance_uses_the_shortest_sufficient_nanometer() {
        assert_eq!(
            minimum_reach_for_distance(1.23).unwrap(),
            Length::from_cm(123).unwrap()
        );
        assert_eq!(
            minimum_reach_for_distance(0.04001).unwrap(),
            Length::parse("40.01 mm").unwrap()
        );
        assert!(minimum_reach_for_distance(-0.1).is_err());
        assert!(minimum_reach_for_distance(f64::NAN).is_err());
    }

    #[test]
    fn colocated_endpoints_still_require_a_positive_cable() {
        let origin = position(0.0, 0.0, 0.0);
        let reach = exact_cable_reach(&origin, &origin).unwrap();
        assert_eq!(reach.minimum_reach(), Length::from_nm(1));
        assert_eq!(reach.span(), Length::ZERO);
    }

    #[test]
    fn invalid_authored_lengths_never_establish_feasibility() {
        for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(matches!(
                exact_authored_connector_length(&connector("left", Some(invalid))),
                Err(AuthoredCableLengthError::InvalidConnectorLength { .. })
            ));
        }
        assert_eq!(
            exact_authored_connector_length(&connector("left", Some(1.0))).unwrap(),
            Some(Length::from_m(1).unwrap())
        );
        assert_eq!(
            exact_authored_connector_length(&connector("left", Some(0.04001))).unwrap(),
            Some(Length::parse("40.01 mm").unwrap())
        );
    }

    /// Independent oracle: the smallest `r >= 0` with `r^2 >= d`, found by
    /// binary search over integers only.
    fn oracle_span_nm(d: u128) -> u128 {
        let (mut low, mut high) = (0u128, 1u128 << 60);
        while low < high {
            let mid = low + (high - low) / 2;
            if mid * mid >= d {
                high = mid;
            } else {
                low = mid + 1;
            }
        }
        low
    }

    fn at_nm(nm: [i64; 3]) -> PositionDef {
        position(
            crate::numeric::nanometers_to_meters(nm[0]),
            crate::numeric::nanometers_to_meters(nm[1]),
            crate::numeric::nanometers_to_meters(nm[2]),
        )
    }

    #[test]
    fn whole_millimeter_spans_keep_their_exact_reach() {
        // The reviewer's pair from RT-ARCH-754: an exact 8800 mm span off the origin.
        let reach =
            exact_cable_reach(&position(0.0, 0.0, 38.193), &position(0.0, 0.0, 46.993)).unwrap();
        assert_eq!(reach.span(), Length::from_mm(8_800).unwrap());
    }

    #[test]
    fn nanometer_spans_are_exact_and_translation_invariant() {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = |bound: i64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 11) % (2 * bound as u64 + 1)) as i64 - bound
        };
        // About +-1000 km, well inside the exact nanometer projection.
        const BOUND: i64 = 1_000_000_000_000_000;
        for _ in 0..2_000 {
            let a = [next(BOUND), next(BOUND), next(BOUND)];
            let b = if next(1) == 0 {
                [a[0], a[1], a[2] + next(BOUND / 2)]
            } else {
                [next(BOUND), next(BOUND), next(BOUND)]
            };
            let d: u128 = (0..3)
                .map(|i| (i128::from(a[i]) - i128::from(b[i])).unsigned_abs().pow(2))
                .sum();
            let reach = exact_cable_reach(&at_nm(a), &at_nm(b))
                .unwrap_or_else(|error| panic!("{a:?} -> {b:?}: {error}"));
            assert_eq!(
                u128::from(reach.span().nm()),
                oracle_span_nm(d),
                "{a:?} -> {b:?}"
            );
            let t = [next(BOUND), next(BOUND), next(BOUND)];
            let shift = |p: [i64; 3]| [p[0] + t[0], p[1] + t[1], p[2] + t[2]];
            let moved = exact_cable_reach(&at_nm(shift(a)), &at_nm(shift(b))).unwrap();
            assert_eq!(moved, reach, "translation by {t:?} changed {a:?} -> {b:?}");
        }
    }

    #[test]
    fn exact_nanometers_inverts_its_projection() {
        for nm in [
            0,
            1,
            -1,
            12_837_500,
            999_999_999,
            crate::numeric::MAX_EXACT_NANOMETERS,
        ] {
            let meters = crate::numeric::nanometers_to_meters(nm);
            assert_eq!(crate::numeric::exact_nanometers(meters), Some(nm), "{nm}");
        }
        // Whole millimeters remain exact nanometers.
        assert_eq!(crate::numeric::exact_nanometers(1.001), Some(1_001_000_000));
        assert_eq!(crate::numeric::exact_nanometers(1e-10), None);
    }

    #[test]
    fn non_nanometer_coordinates_fail_closed() {
        assert_eq!(
            exact_cable_reach(
                &position(0.0, 0.0, 0.0),
                &position(1.000_000_000_1, 0.0, 0.0)
            ),
            Err(CableGeometryError::NonNanometerCoordinate {
                endpoint: "destination",
                axis: "x",
            })
        );
        assert_eq!(
            exact_cable_reach(&position(f64::NAN, 0.0, 0.0), &position(0.0, 0.0, 0.0)),
            Err(CableGeometryError::NonFiniteCoordinate {
                endpoint: "source",
                axis: "x",
            })
        );
    }
}
