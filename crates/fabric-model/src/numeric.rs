//! Exact, topology-neutral numeric helpers shared by schema validation and planners.

use crate::tier_error::{Result, TierError};

/// Stable failure detail for ratios that cannot be represented exactly.
pub const OVERSUBSCRIPTION_RANGE_ERROR: &str =
    "oversubscription exceeds supported exact decimal rational range";

/// Convert an authored meter value to its exact positive whole-centimeter row.
///
/// Decimal meter values are represented as binary `f64`, so testing
/// `(meters * 100).fract()` rejects valid source decimals such as `0.07` and
/// `0.29`. The authoritative predicate is an exact round trip through the
/// persisted integer unit: select the nearest candidate centimeter and accept
/// it only when `candidate / 100` reproduces the original `f64`.
pub fn positive_whole_centimeters(meters: f64) -> Option<u32> {
    if !meters.is_finite() || meters <= 0.0 {
        return None;
    }
    let candidate = (meters * 100.0).round();
    if !candidate.is_finite() || candidate < 1.0 || candidate > f64::from(u32::MAX) {
        return None;
    }
    let centimeters = candidate as u32;
    (f64::from(centimeters) / 100.0 == meters).then_some(centimeters)
}

/// Largest authored millimeter magnitude whose meter projection `mm / 1000`
/// stays injective and exactly invertible (`2^52 - 1`).
pub const MAX_EXACT_MILLIMETERS: i64 = 4_503_599_627_370_495;

/// Recover the exact integer millimeter value behind an authored meter
/// coordinate.
///
/// Native lowering projects integer millimeters as `mm as f64 / 1000.0`. This
/// inverts that projection exactly: the nearest candidate and its neighbors
/// are accepted only when they lie within [`MAX_EXACT_MILLIMETERS`] and
/// reproduce the original `f64`. Any other value is not a whole millimeter.
pub fn exact_millimeters(meters: f64) -> Option<i64> {
    if !meters.is_finite() {
        return None;
    }
    let candidate = (meters * 1000.0).round();
    let limit = MAX_EXACT_MILLIMETERS as f64;
    if !(-limit - 1.0..=limit + 1.0).contains(&candidate) {
        return None;
    }
    let candidate = candidate as i64;
    [candidate, candidate - 1, candidate + 1]
        .into_iter()
        .find(|mm| {
            (-MAX_EXACT_MILLIMETERS..=MAX_EXACT_MILLIMETERS).contains(mm)
                && *mm as f64 / 1000.0 == meters
        })
}

/// Largest nanometer magnitude whose meter projection `nm / 1e9` stays
/// injective and exactly invertible (`2^52 - 1`, about 4,500 km). Below
/// 2^22 m the spacing of `f64` values is under one nanometer, so distinct
/// nanometer counts project to distinct meters.
pub const MAX_EXACT_NANOMETERS: i64 = 4_503_599_627_370_495;

/// Project signed nanometers to their exact `f64` meter value.
pub fn nanometers_to_meters(nanometers: i64) -> f64 {
    nanometers as f64 / 1e9
}

/// Recover the exact integer nanometer value behind a meter coordinate
/// (RT-ARCH-797).
///
/// The inverse of [`nanometers_to_meters`]: the nearest candidate and its
/// neighbors are accepted only within [`MAX_EXACT_NANOMETERS`] and only when
/// they reproduce the original `f64`. Every whole-millimeter value from
/// [`exact_millimeters`] is also an exact nanometer value.
pub fn exact_nanometers(meters: f64) -> Option<i64> {
    if !meters.is_finite() {
        return None;
    }
    let candidate = (meters * 1e9).round();
    let limit = MAX_EXACT_NANOMETERS as f64;
    if !(-limit - 1.0..=limit + 1.0).contains(&candidate) {
        return None;
    }
    let candidate = candidate as i64;
    [candidate, candidate - 1, candidate + 1]
        .into_iter()
        .find(|nm| {
            (-MAX_EXACT_NANOMETERS..=MAX_EXACT_NANOMETERS).contains(nm)
                && nanometers_to_meters(*nm) == meters
        })
}

/// An authored positive meter value as an exact [`crate::length::Length`].
pub fn positive_exact_length(meters: f64) -> Option<crate::length::Length> {
    exact_nanometers(meters)
        .filter(|nm| *nm > 0)
        .map(|nm| crate::length::Length::from_nm(nm as u64))
}

fn gcd_u128(mut lhs: u128, mut rhs: u128) -> u128 {
    while rhs != 0 {
        let remainder = lhs % rhs;
        lhs = rhs;
        rhs = remainder;
    }
    lhs
}

fn exact_decimal_ratio(value: f64) -> Result<(u64, u64)> {
    let representation = value.to_string();
    let (mantissa, exponent) = representation
        .split_once(['e', 'E'])
        .map(|(mantissa, exponent)| exponent.parse::<i32>().map(|exponent| (mantissa, exponent)))
        .transpose()
        .map_err(|_| TierError::InvalidIntent(OVERSUBSCRIPTION_RANGE_ERROR.into()))?
        .unwrap_or((representation.as_str(), 0));
    let mut significand = 0u128;
    let mut fractional_digits = 0i32;
    let mut after_decimal = false;
    for byte in mantissa.bytes() {
        match byte {
            b'0'..=b'9' => {
                significand = significand
                    .checked_mul(10)
                    .and_then(|current| current.checked_add(u128::from(byte - b'0')))
                    .ok_or_else(|| TierError::InvalidIntent(OVERSUBSCRIPTION_RANGE_ERROR.into()))?;
                fractional_digits += i32::from(after_decimal);
            }
            b'.' if !after_decimal => after_decimal = true,
            _ => {
                return Err(TierError::InvalidIntent(
                    OVERSUBSCRIPTION_RANGE_ERROR.into(),
                ));
            }
        }
    }
    let decimal_exponent = exponent
        .checked_sub(fractional_digits)
        .ok_or_else(|| TierError::InvalidIntent(OVERSUBSCRIPTION_RANGE_ERROR.into()))?;
    let (numerator, denominator) = if decimal_exponent >= 0 {
        let scale = 10u128
            .checked_pow(decimal_exponent as u32)
            .ok_or_else(|| TierError::InvalidIntent(OVERSUBSCRIPTION_RANGE_ERROR.into()))?;
        let numerator = significand
            .checked_mul(scale)
            .ok_or_else(|| TierError::InvalidIntent(OVERSUBSCRIPTION_RANGE_ERROR.into()))?;
        (numerator, 1)
    } else {
        let scale = 10u128
            .checked_pow(decimal_exponent.unsigned_abs())
            .ok_or_else(|| TierError::InvalidIntent(OVERSUBSCRIPTION_RANGE_ERROR.into()))?;
        (significand, scale)
    };
    let divisor = gcd_u128(numerator, denominator);
    let numerator = u64::try_from(numerator / divisor)
        .map_err(|_| TierError::InvalidIntent(OVERSUBSCRIPTION_RANGE_ERROR.into()))?;
    let denominator = u64::try_from(denominator / divisor)
        .map_err(|_| TierError::InvalidIntent(OVERSUBSCRIPTION_RANGE_ERROR.into()))?;
    Ok((numerator, denominator))
}

/// Exact rational downlink share `ratio / (ratio + 1)`.
pub fn oversubscription_downlink_fraction(oversub: f64) -> Result<(u64, u64)> {
    if !oversub.is_finite() || oversub <= 0.0 {
        return Err(TierError::InvalidIntent(format!(
            "oversubscription must be finite and greater than zero, got {oversub}"
        )));
    }
    let (numerator, ratio_denominator) = exact_decimal_ratio(oversub)?;
    let denominator = numerator
        .checked_add(ratio_denominator)
        .ok_or_else(|| TierError::InvalidIntent(OVERSUBSCRIPTION_RANGE_ERROR.into()))?;
    Ok((numerator, denominator))
}

/// Exact integer port split for a topology-neutral radix and ratio.
pub fn resolve_oversubscription_port_split(
    effective_ports: u32,
    oversub: f64,
) -> Result<(u32, u32)> {
    let (numerator, denominator) = oversubscription_downlink_fraction(oversub)?;
    let downlinks =
        (u128::from(effective_ports) * u128::from(numerator) / u128::from(denominator)) as u32;
    Ok((downlinks, effective_ports.saturating_sub(downlinks)))
}

#[cfg(test)]
mod tests {
    use super::{exact_millimeters, positive_whole_centimeters, MAX_EXACT_MILLIMETERS};

    #[test]
    fn exact_millimeters_round_trip_the_projection_range() {
        for mm in [
            0,
            1,
            -1,
            MAX_EXACT_MILLIMETERS,
            -MAX_EXACT_MILLIMETERS,
            38_193,
            46_993,
        ] {
            assert_eq!(exact_millimeters(mm as f64 / 1000.0), Some(mm), "{mm}");
        }
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for _ in 0..10_000 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let span = 2 * MAX_EXACT_MILLIMETERS as u64 + 1;
            let mm = ((state >> 1) % span) as i64 - MAX_EXACT_MILLIMETERS;
            assert_eq!(exact_millimeters(mm as f64 / 1000.0), Some(mm), "{mm}");
        }
        for invalid in [
            1.000_001,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            4_503_599_627_370.496,
        ] {
            assert_eq!(exact_millimeters(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn whole_centimeters_accept_decimal_round_trip_boundaries() {
        assert_eq!(positive_whole_centimeters(0.07), Some(7));
        assert_eq!(positive_whole_centimeters(0.29), Some(29));
        assert_eq!(positive_whole_centimeters(42.42), Some(4_242));
    }

    #[test]
    fn whole_centimeters_reject_non_integral_nonpositive_and_nonfinite_values() {
        assert_eq!(positive_whole_centimeters(0.071), None);
        assert_eq!(positive_whole_centimeters(0.0), None);
        assert_eq!(positive_whole_centimeters(f64::NAN), None);
        assert_eq!(positive_whole_centimeters(f64::INFINITY), None);
    }

    #[test]
    fn every_sampled_positive_u32_centimeter_value_round_trips_exactly() {
        for centimeters in [1, 7, 29, u32::MAX] {
            assert_eq!(
                positive_whole_centimeters(f64::from(centimeters) / 100.0),
                Some(centimeters),
            );
        }

        let mut state = 0x7a31_9d4bu32;
        for _ in 0..10_000 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let centimeters = state.max(1);
            let meters = f64::from(centimeters) / 100.0;
            assert_eq!(positive_whole_centimeters(meters), Some(centimeters),);
            assert_eq!(
                positive_whole_centimeters(meters + 0.001),
                None,
                "sub-centimeter value adjacent to {centimeters}cm was accepted",
            );
        }
    }
}
