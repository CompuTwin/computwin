//! Exact physical lengths (RT-ARCH-797).
//!
//! Authors and readers use units (`40.01 mm`, `2.5 m`); every length is held
//! internally as a whole number of nanometers. KiCad's internal unit is 1 nm,
//! so every board coordinate is exact, and `u64` nanometers covers more than
//! 18 million km. Conversion from an authored decimal and unit is exact or
//! rejected: a value finer than one nanometer is an error, never rounded.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Nanometers in one unit of each supported authoring unit.
const NM_PER_UM: u64 = 1_000;
const NM_PER_MM: u64 = 1_000_000;
const NM_PER_CM: u64 = 10_000_000;
const NM_PER_M: u64 = 1_000_000_000;

/// One authoring unit for a length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LengthUnit {
    Nanometers,
    Micrometers,
    Millimeters,
    Centimeters,
    Meters,
}

impl LengthUnit {
    /// Nanometers in one of this unit.
    pub const fn nanometers(self) -> u64 {
        match self {
            Self::Nanometers => 1,
            Self::Micrometers => NM_PER_UM,
            Self::Millimeters => NM_PER_MM,
            Self::Centimeters => NM_PER_CM,
            Self::Meters => NM_PER_M,
        }
    }

    /// Decimal digits after the point that still name whole nanometers.
    const fn fraction_digits(self) -> u32 {
        match self {
            Self::Nanometers => 0,
            Self::Micrometers => 3,
            Self::Millimeters => 6,
            Self::Centimeters => 7,
            Self::Meters => 9,
        }
    }

    /// Short symbol used in messages and authored text.
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Nanometers => "nm",
            Self::Micrometers => "um",
            Self::Millimeters => "mm",
            Self::Centimeters => "cm",
            Self::Meters => "m",
        }
    }

    /// Parse a unit symbol. `µm` is accepted as a spelling of `um`.
    pub fn parse(symbol: &str) -> Option<Self> {
        Some(match symbol {
            "nm" => Self::Nanometers,
            "um" | "µm" | "μm" => Self::Micrometers,
            "mm" => Self::Millimeters,
            "cm" => Self::Centimeters,
            "m" => Self::Meters,
            _ => return None,
        })
    }
}

/// An authored length cannot be held exactly.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LengthError {
    #[error("length '{text}' is not a decimal number")]
    NotDecimal { text: String },
    #[error("length '{text}' has no unit; use nm, um, mm, cm or m")]
    MissingUnit { text: String },
    #[error("length '{text}' has unknown unit '{unit}'; use nm, um, mm, cm or m")]
    UnknownUnit { text: String, unit: String },
    #[error("length '{text}' is finer than one nanometer")]
    FinerThanNanometer { text: String },
    #[error("length '{text}' is too large")]
    TooLarge { text: String },
    #[error("length '{text}' must be positive")]
    NotPositive { text: String },
}

/// A non-negative physical length, held as whole nanometers.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Length(u64);

impl Length {
    pub const ZERO: Self = Self(0);

    pub const fn from_nm(nanometers: u64) -> Self {
        Self(nanometers)
    }

    pub const fn nm(self) -> u64 {
        self.0
    }

    /// Whole units of `unit`, or `None` on overflow.
    pub const fn from_whole(value: u64, unit: LengthUnit) -> Option<Self> {
        match value.checked_mul(unit.nanometers()) {
            Some(nm) => Some(Self(nm)),
            None => None,
        }
    }

    pub const fn from_mm(millimeters: u64) -> Option<Self> {
        Self::from_whole(millimeters, LengthUnit::Millimeters)
    }

    pub const fn from_cm(centimeters: u64) -> Option<Self> {
        Self::from_whole(centimeters, LengthUnit::Centimeters)
    }

    pub const fn from_m(meters: u64) -> Option<Self> {
        Self::from_whole(meters, LengthUnit::Meters)
    }

    /// Parse an exact decimal in `unit`, for example `("12.8375", Millimeters)`.
    pub fn from_decimal(text: &str, unit: LengthUnit) -> Result<Self, LengthError> {
        let label = || format!("{text} {}", unit.symbol());
        let nm = decimal_to_scaled(text, unit.fraction_digits()).map_err(|kind| match kind {
            DecimalError::NotDecimal => LengthError::NotDecimal { text: label() },
            DecimalError::TooFine => LengthError::FinerThanNanometer { text: label() },
            DecimalError::TooLarge => LengthError::TooLarge { text: label() },
            DecimalError::Negative => LengthError::NotPositive { text: label() },
        })?;
        Ok(Self(nm))
    }

    /// Parse text with a unit, such as `40.01mm` or `2.5 m`.
    pub fn parse(text: &str) -> Result<Self, LengthError> {
        let trimmed = text.trim();
        let split = trimmed
            .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
            .ok_or_else(|| LengthError::MissingUnit { text: text.into() })?;
        let (number, unit) = trimmed.split_at(split);
        let unit = unit.trim();
        let unit = LengthUnit::parse(unit).ok_or_else(|| LengthError::UnknownUnit {
            text: text.into(),
            unit: unit.into(),
        })?;
        Self::from_decimal(number.trim(), unit)
    }

    /// Exact `f64` meter projection. Lengths up to
    /// [`crate::numeric::MAX_EXACT_NANOMETERS`] invert exactly through
    /// [`crate::numeric::exact_nanometers`].
    pub fn meters(self) -> f64 {
        self.0 as f64 / NM_PER_M as f64
    }

    /// The length in whole `unit`s when it is exactly that, else `None`.
    pub const fn whole(self, unit: LengthUnit) -> Option<u64> {
        let per = unit.nanometers();
        if self.0.is_multiple_of(per) {
            Some(self.0 / per)
        } else {
            None
        }
    }

    /// Smallest whole `unit` count at least this length.
    pub const fn ceil_whole(self, unit: LengthUnit) -> u64 {
        self.0.div_ceil(unit.nanometers())
    }

    pub const fn checked_add(self, other: Self) -> Option<Self> {
        match self.0.checked_add(other.0) {
            Some(nm) => Some(Self(nm)),
            None => None,
        }
    }

    /// Exact decimal text in `unit`, with trailing zeros removed.
    pub fn in_unit(self, unit: LengthUnit) -> String {
        format_scaled(self.0, unit.fraction_digits())
    }
}

/// Readable exact text: meters from one meter up, millimeters below, and
/// nanometers below one micrometer. Never rounds.
impl fmt::Display for Length {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let unit = if self.0 >= NM_PER_M {
            LengthUnit::Meters
        } else if self.0 >= NM_PER_UM {
            LengthUnit::Millimeters
        } else {
            LengthUnit::Nanometers
        };
        write!(f, "{} {}", self.in_unit(unit), unit.symbol())
    }
}

enum DecimalError {
    NotDecimal,
    TooFine,
    TooLarge,
    Negative,
}

/// `text * 10^digits` as an exact integer.
fn decimal_to_scaled(text: &str, digits: u32) -> Result<u64, DecimalError> {
    let text = text.strip_prefix('+').unwrap_or(text);
    if text.starts_with('-') {
        return Err(DecimalError::Negative);
    }
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty() && fraction.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(DecimalError::NotDecimal);
    }
    let significant = fraction.trim_end_matches('0');
    if significant.len() > digits as usize {
        return Err(DecimalError::TooFine);
    }
    let mut value: u64 = 0;
    for b in whole.bytes() {
        value = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(u64::from(b - b'0')))
            .ok_or(DecimalError::TooLarge)?;
    }
    let mut scaled = value
        .checked_mul(10u64.pow(digits))
        .ok_or(DecimalError::TooLarge)?;
    let mut place = 10u64.pow(digits);
    for b in significant.bytes() {
        place /= 10;
        scaled = scaled
            .checked_add(u64::from(b - b'0') * place)
            .ok_or(DecimalError::TooLarge)?;
    }
    Ok(scaled)
}

fn format_scaled(value: u64, digits: u32) -> String {
    if digits == 0 {
        return value.to_string();
    }
    let scale = 10u64.pow(digits);
    let whole = value / scale;
    let fraction = value % scale;
    if fraction == 0 {
        return whole.to_string();
    }
    let fraction = format!("{fraction:0width$}", width = digits as usize);
    format!("{whole}.{}", fraction.trim_end_matches('0'))
}

/// Parse a signed exact decimal in `unit` to signed nanometers.
pub fn signed_nanometers(text: &str, unit: LengthUnit) -> Result<i64, LengthError> {
    let (negative, magnitude) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let length = Length::from_decimal(magnitude, unit).map_err(|error| match error {
        LengthError::NotPositive { .. } => LengthError::NotDecimal {
            text: format!("{text} {}", unit.symbol()),
        },
        other => other,
    })?;
    let nm = i64::try_from(length.nm()).map_err(|_| LengthError::TooLarge {
        text: format!("{text} {}", unit.symbol()),
    })?;
    Ok(if negative { -nm } else { nm })
}

/// Exact decimal text of signed nanometers in `unit`.
pub fn format_signed(nanometers: i64, unit: LengthUnit) -> String {
    let text = Length::from_nm(nanometers.unsigned_abs()).in_unit(unit);
    if nanometers < 0 {
        format!("-{text}")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_decimals_are_exact() {
        assert_eq!(
            Length::from_decimal("12.8375", LengthUnit::Millimeters)
                .unwrap()
                .nm(),
            12_837_500
        );
        assert_eq!(Length::parse("40.01mm").unwrap().nm(), 40_010_000);
        assert_eq!(Length::parse("2.5 m").unwrap().nm(), 2_500_000_000);
        assert_eq!(Length::parse("300 cm").unwrap(), Length::from_m(3).unwrap());
        assert_eq!(Length::parse("1.000 um").unwrap().nm(), 1_000);
        assert_eq!(Length::parse("7nm").unwrap().nm(), 7);
    }

    #[test]
    fn finer_than_a_nanometer_is_rejected_not_rounded() {
        assert!(matches!(
            Length::from_decimal("12.8375001", LengthUnit::Millimeters),
            Err(LengthError::FinerThanNanometer { .. })
        ));
        assert!(matches!(
            Length::parse("0.5 nm"),
            Err(LengthError::FinerThanNanometer { .. })
        ));
        assert!(matches!(
            Length::parse("12"),
            Err(LengthError::MissingUnit { .. })
        ));
        assert!(matches!(
            Length::parse("12 in"),
            Err(LengthError::UnknownUnit { .. })
        ));
        assert!(matches!(
            Length::parse("-1 mm"),
            Err(LengthError::NotPositive { .. })
        ));
        assert!(matches!(
            Length::parse("1.2.3 mm"),
            Err(LengthError::NotDecimal { .. })
        ));
    }

    #[test]
    fn display_is_readable_and_exact() {
        assert_eq!(Length::parse("40.01 mm").unwrap().to_string(), "40.01 mm");
        assert_eq!(
            Length::parse("12.8375 mm").unwrap().to_string(),
            "12.8375 mm"
        );
        assert_eq!(Length::from_cm(300).unwrap().to_string(), "3 m");
        assert_eq!(Length::from_nm(1_000_000_001).to_string(), "1.000000001 m");
        assert_eq!(Length::from_nm(500).to_string(), "500 nm");
    }

    #[test]
    fn signed_coordinates_round_trip() {
        let nm = signed_nanometers("-12.8375", LengthUnit::Millimeters).unwrap();
        assert_eq!(nm, -12_837_500);
        assert_eq!(format_signed(nm, LengthUnit::Millimeters), "-12.8375");
        assert_eq!(format_signed(5_000_000, LengthUnit::Millimeters), "5");
    }

    #[test]
    fn whole_unit_views() {
        let length = Length::parse("40.01 mm").unwrap();
        assert_eq!(length.whole(LengthUnit::Centimeters), None);
        assert_eq!(length.ceil_whole(LengthUnit::Centimeters), 5);
        assert_eq!(
            Length::from_cm(3).unwrap().whole(LengthUnit::Millimeters),
            Some(30)
        );
    }
}
