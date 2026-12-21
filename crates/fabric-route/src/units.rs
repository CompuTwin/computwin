//! Exact integer nanometer units.
//!
//! Every coordinate and length in this crate is an integer count of
//! nanometers. Decimal source values are converted exactly or rejected; no
//! coordinate is ever rounded. The only rounding is upward, when a Euclidean
//! segment length (an integer square root) is not a whole nanometer.

use serde::{Deserialize, Serialize};

use crate::RouteError;

/// A length in whole nanometers. In JSON it is exact readable text with a
/// unit, such as `"40.01 mm"`: authors and readers never handle raw
/// nanometers (RT-ARCH-797). Parsing accepts `nm`, `um`, `mm`, `cm`, `m`,
/// `mil` and `inch`, and rejects anything finer than one nanometer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Nm(pub u64);

impl Serialize for Nm {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Nm {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Nm::parse(&text).map_err(serde::de::Error::custom)
    }
}

impl Nm {
    pub const ZERO: Nm = Nm(0);

    /// Parse an exact nonnegative length with its unit, such as `40.01 mm`
    /// or `2.5m`.
    pub fn parse(text: &str) -> Result<Nm, RouteError> {
        let trimmed = text.trim();
        let split = trimmed
            .find(|c: char| c.is_ascii_alphabetic())
            .ok_or_else(|| RouteError::Parse(format!("length '{text}' has no unit")))?;
        let (number, unit) = trimmed.split_at(split);
        let per_unit = match unit.trim() {
            "nm" => 1,
            "m" => 1_000_000_000,
            other => unit_nanometers(other)?,
        };
        let nm = decimal_to_nm(number.trim(), per_unit, 1)?;
        u64::try_from(nm)
            .map(Nm)
            .map_err(|_| RouteError::OutOfRange(format!("length '{text}' is negative")))
    }

    pub fn checked_add(self, other: Nm) -> Option<Nm> {
        self.0.checked_add(other.0).map(Nm)
    }
}

impl std::fmt::Display for Nm {
    /// Readable millimeters with only the digits needed, for example `40.01 mm`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let whole = self.0 / 1_000_000;
        let frac = self.0 % 1_000_000;
        if frac == 0 {
            write!(f, "{whole} mm")
        } else {
            let digits = format!("{frac:06}");
            write!(f, "{whole}.{} mm", digits.trim_end_matches('0'))
        }
    }
}

/// A point in exact integer nanometers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Point {
    pub x: i64,
    pub y: i64,
}

impl Point {
    pub const fn new(x: i64, y: i64) -> Self {
        Self { x, y }
    }
}

/// Largest coordinate magnitude accepted, in nanometers (2^29 nm, about
/// 536 mm). Connectivity uses doubled coordinates and exact 128-bit products;
/// this bound keeps every product in range. Larger boards are rejected.
pub const MAX_COORDINATE_NM: i64 = 1 << 29;

/// Nanometers in one Specctra length unit.
pub fn unit_nanometers(unit: &str) -> Result<u64, RouteError> {
    Ok(match unit.to_ascii_lowercase().as_str() {
        "inch" => 25_400_000,
        "mil" => 25_400,
        "cm" => 10_000_000,
        "mm" => 1_000_000,
        "um" => 1_000,
        other => {
            return Err(RouteError::Parse(format!(
                "unsupported Specctra unit '{other}'"
            )))
        }
    })
}

/// Convert a decimal source value in units of `numerator / denominator`
/// nanometers to exact integer nanometers, rejecting values that are not a
/// whole nanometer. `1799.999000` um is 1 799 999 nm; `0.0001` um is rejected.
pub fn decimal_to_nm(text: &str, numerator: u64, denominator: u64) -> Result<i64, RouteError> {
    let not_exact = || {
        RouteError::NotExact(format!(
            "'{text}' is not a whole nanometer (scale {numerator}/{denominator} nm)"
        ))
    };
    let invalid = || RouteError::Parse(format!("invalid number '{text}'"));
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let (int_part, frac_part) = digits.split_once('.').unwrap_or((digits, ""));
    if int_part.is_empty() && frac_part.is_empty() {
        return Err(invalid());
    }
    if !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(invalid());
    }
    let frac_part = frac_part.trim_end_matches('0');
    let mut mantissa: u128 = 0;
    for b in int_part.bytes().chain(frac_part.bytes()) {
        mantissa = mantissa
            .checked_mul(10)
            .and_then(|m| m.checked_add(u128::from(b - b'0')))
            .ok_or_else(invalid)?;
    }
    let scale = 10u128
        .checked_pow(u32::try_from(frac_part.len()).map_err(|_| invalid())?)
        .ok_or_else(not_exact)?;
    let numerator_total = mantissa
        .checked_mul(u128::from(numerator))
        .ok_or_else(invalid)?;
    let divisor = scale
        .checked_mul(u128::from(denominator))
        .ok_or_else(invalid)?;
    if numerator_total % divisor != 0 {
        return Err(not_exact());
    }
    let magnitude = i64::try_from(numerator_total / divisor).map_err(|_| invalid())?;
    Ok(if negative { -magnitude } else { magnitude })
}

/// Reject a coordinate outside [`MAX_COORDINATE_NM`].
pub fn bounded(point: Point) -> Result<Point, RouteError> {
    if point.x.abs() > MAX_COORDINATE_NM || point.y.abs() > MAX_COORDINATE_NM {
        return Err(RouteError::OutOfRange(format!(
            "coordinate ({}, {}) nm exceeds the supported ±{} nm board extent",
            point.x, point.y, MAX_COORDINATE_NM
        )));
    }
    Ok(point)
}

/// Euclidean length of one segment, rounded up to the next whole nanometer.
pub fn segment_length(a: Point, b: Point) -> Nm {
    let dx = i128::from(a.x) - i128::from(b.x);
    let dy = i128::from(a.y) - i128::from(b.y);
    let squared = (dx * dx + dy * dy) as u128;
    let root = squared.isqrt();
    let ceil = if root * root == squared {
        root
    } else {
        root + 1
    };
    Nm(u64::try_from(ceil).expect("bounded coordinates give a bounded length"))
}

/// Total length of a polyline: each segment rounded up separately, then summed.
pub fn path_length(points: &[Point]) -> Nm {
    points
        .windows(2)
        .map(|w| segment_length(w[0], w[1]))
        .fold(Nm::ZERO, |acc, l| {
            acc.checked_add(l).expect("bounded length sum")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_are_readable_text_with_units_and_exact() {
        assert_eq!(Nm::parse("40.01 mm").unwrap(), Nm(40_010_000));
        assert_eq!(Nm::parse("2.5m").unwrap(), Nm(2_500_000_000));
        assert_eq!(Nm::parse("12.8375mm").unwrap(), Nm(12_837_500));
        assert!(Nm::parse("0.0000001 mm").is_err());
        assert!(Nm::parse("40").is_err());
        assert!(Nm::parse("-1 mm").is_err());
        assert_eq!(
            serde_json::to_string(&Nm(40_010_000)).unwrap(),
            "\"40.01 mm\""
        );
        assert_eq!(
            serde_json::from_str::<Nm>("\"40.01 mm\"").unwrap(),
            Nm(40_010_000)
        );
    }

    #[test]
    fn decimal_um_converts_exactly() {
        assert_eq!(decimal_to_nm("1799.999000", 1_000, 1).unwrap(), 1_799_999);
        assert_eq!(decimal_to_nm("-21299.999", 1_000, 1).unwrap(), -21_299_999);
        assert_eq!(decimal_to_nm("12837.5", 1_000, 1).unwrap(), 12_837_500);
        assert_eq!(decimal_to_nm("47734.7", 1_000, 1).unwrap(), 47_734_700);
        assert_eq!(decimal_to_nm("0", 1_000, 1).unwrap(), 0);
        assert_eq!(decimal_to_nm("1", 25_400, 1).unwrap(), 25_400);
    }

    #[test]
    fn resolution_scaled_integers_convert_exactly() {
        // SES: um at resolution 10 means one unit is 100 nm.
        assert_eq!(decimal_to_nm("635250", 1_000, 10).unwrap(), 63_525_000);
        // mil at resolution 10000: 2.54 nm per unit, exact only for some values.
        assert_eq!(decimal_to_nm("50", 25_400, 10_000).unwrap(), 127);
        assert!(matches!(
            decimal_to_nm("1", 25_400, 10_000),
            Err(RouteError::NotExact(_))
        ));
    }

    #[test]
    fn sub_nanometer_values_are_rejected_not_rounded() {
        assert!(matches!(
            decimal_to_nm("0.0001", 1_000, 1),
            Err(RouteError::NotExact(_))
        ));
        assert!(matches!(
            decimal_to_nm("12.8375001", 1_000_000, 1),
            Err(RouteError::NotExact(_))
        ));
        assert!(decimal_to_nm("1e3", 1_000, 1).is_err());
        assert!(decimal_to_nm("", 1_000, 1).is_err());
    }

    #[test]
    fn segment_length_rounds_up_only_when_inexact() {
        assert_eq!(segment_length(Point::new(0, 0), Point::new(3, 4)), Nm(5));
        // sqrt(2) = 1.414.. rounds up to 2.
        assert_eq!(segment_length(Point::new(0, 0), Point::new(1, 1)), Nm(2));
        assert_eq!(
            path_length(&[Point::new(0, 0), Point::new(3, 4), Point::new(3, 10)]),
            Nm(11)
        );
    }

    #[test]
    fn display_is_readable_millimeters() {
        assert_eq!(Nm(40_010_000).to_string(), "40.01 mm");
        assert_eq!(Nm(40_000_000).to_string(), "40 mm");
        assert_eq!(Nm(12_837_500).to_string(), "12.8375 mm");
        assert_eq!(Nm(1).to_string(), "0.000001 mm");
    }
}
