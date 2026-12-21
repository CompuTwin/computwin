//! Exact integer arithmetic under the three-dimensional frames of [`super`] (RT-ARCH-820 stage a).
//!
//! Two pieces, integer only (no `f64`, no `libm`), so every platform gives the same bits:
//!
//! - [`Wide`]: a signed 256-bit integer, enough for a sum of products of Q60 numbers (each
//!   product is up to 2^122 and the unit-vector scaling works in Q120). Only what the frames need:
//!   a widening multiply of two `i128`, an exact sum, a shift, a square root, a division, and the
//!   two roundings (to Q60 by shifting, and by dividing), each to nearest with ties away from zero.
//! - [`Phi`]: an element `a + b * phi` of the ring of integers of `Q(sqrt 5)`, `phi` the golden
//!   ratio, `phi^2 = phi + 1`. Because `phi` is irrational, `a + b * phi == 0` exactly when
//!   `a == b == 0`, so a dot product of two vectors over this ring is zero if and only if both its
//!   integers are. That is the exact orthogonality check of `RT_ORIENTATION_AXES`.
use anyhow::{ensure, Result};

/// An unsigned 256-bit integer: `hi * 2^128 + lo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct U256 {
    pub hi: u128,
    pub lo: u128,
}

const LOW_64: u128 = u64::MAX as u128;

impl U256 {
    pub const ZERO: U256 = U256 { hi: 0, lo: 0 };

    pub fn from_u128(value: u128) -> U256 {
        U256 { hi: 0, lo: value }
    }

    pub fn is_zero(self) -> bool {
        self == U256::ZERO
    }

    /// The exact product of two `u128` (schoolbook over 64-bit limbs).
    pub fn widening_mul(a: u128, b: u128) -> U256 {
        let (a0, a1) = (a & LOW_64, a >> 64);
        let (b0, b1) = (b & LOW_64, b >> 64);
        let ll = a0 * b0;
        let lh = a0 * b1;
        let hl = a1 * b0;
        let hh = a1 * b1;
        // At most 3 * (2^64 - 1) + 2^64: fits.
        let middle = (ll >> 64) + (lh & LOW_64) + (hl & LOW_64);
        U256 {
            lo: (ll & LOW_64) | ((middle & LOW_64) << 64),
            hi: hh + (lh >> 64) + (hl >> 64) + (middle >> 64),
        }
    }

    /// The sum, which must fit in 256 bits.
    pub fn add(self, other: U256) -> U256 {
        let (lo, carry) = self.lo.overflowing_add(other.lo);
        U256 {
            lo,
            hi: self.hi + other.hi + u128::from(carry),
        }
    }

    /// The difference, `self >= other`.
    pub fn sub(self, other: U256) -> U256 {
        debug_assert!(self >= other);
        let (lo, borrow) = self.lo.overflowing_sub(other.lo);
        U256 {
            lo,
            hi: self.hi - other.hi - u128::from(borrow),
        }
    }

    /// Shift left by `n < 256` bits; bits shifted out are lost.
    pub fn shl(self, n: u32) -> U256 {
        match n {
            0 => self,
            1..=127 => U256 {
                hi: (self.hi << n) | (self.lo >> (128 - n)),
                lo: self.lo << n,
            },
            _ => U256 {
                hi: self.lo << (n - 128),
                lo: 0,
            },
        }
    }

    /// Shift right by `n < 256` bits.
    pub fn shr(self, n: u32) -> U256 {
        match n {
            0 => self,
            1..=127 => U256 {
                hi: self.hi >> n,
                lo: (self.lo >> n) | (self.hi << (128 - n)),
            },
            _ => U256 {
                hi: 0,
                lo: self.hi >> (n - 128),
            },
        }
    }

    fn bit(self, index: u32) -> bool {
        if index >= 128 {
            (self.hi >> (index - 128)) & 1 == 1
        } else {
            (self.lo >> index) & 1 == 1
        }
    }

    /// `floor(sqrt(self))`, which always fits in 128 bits (the bit-by-bit method).
    pub fn isqrt(self) -> u128 {
        let mut rest = self;
        let mut root = U256::ZERO;
        let mut bit = U256 {
            hi: 1 << 126,
            lo: 0,
        };
        while bit > rest {
            bit = bit.shr(2);
        }
        while !bit.is_zero() {
            let trial = root.add(bit);
            if rest >= trial {
                rest = rest.sub(trial);
                root = root.shr(1).add(bit);
            } else {
                root = root.shr(1);
            }
            bit = bit.shr(2);
        }
        debug_assert_eq!(root.hi, 0);
        root.lo
    }

    /// Quotient and remainder of a division by a nonzero `u128` (binary long division).
    pub fn div_rem(self, divisor: u128) -> (U256, u128) {
        assert!(divisor != 0, "division by zero");
        let mut quotient = U256::ZERO;
        let mut remainder = U256::ZERO;
        for index in (0..256).rev() {
            remainder = remainder.shl(1);
            remainder.lo |= u128::from(self.bit(index));
            if remainder >= U256::from_u128(divisor) {
                remainder = remainder.sub(U256::from_u128(divisor));
                if index >= 128 {
                    quotient.hi |= 1 << (index - 128);
                } else {
                    quotient.lo |= 1 << index;
                }
            }
        }
        debug_assert_eq!(remainder.hi, 0);
        (quotient, remainder.lo)
    }
}

/// A signed 256-bit integer, sign and magnitude.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wide {
    negative: bool,
    magnitude: U256,
}

impl Wide {
    pub const ZERO: Wide = Wide {
        negative: false,
        magnitude: U256::ZERO,
    };

    fn make(negative: bool, magnitude: U256) -> Wide {
        Wide {
            negative: negative && !magnitude.is_zero(),
            magnitude,
        }
    }

    pub fn from_i128(value: i128) -> Wide {
        Wide::make(value < 0, U256::from_u128(value.unsigned_abs()))
    }

    /// The exact product of two `i128`.
    pub fn mul(a: i128, b: i128) -> Wide {
        Wide::make(
            (a < 0) != (b < 0),
            U256::widening_mul(a.unsigned_abs(), b.unsigned_abs()),
        )
    }

    pub fn is_negative(self) -> bool {
        self.negative
    }

    pub fn is_zero(self) -> bool {
        self.magnitude.is_zero()
    }

    pub fn magnitude(self) -> U256 {
        self.magnitude
    }

    /// The exact sum (which must fit in 256 bits).
    pub fn add(self, other: Wide) -> Wide {
        if self.negative == other.negative {
            return Wide::make(self.negative, self.magnitude.add(other.magnitude));
        }
        if self.magnitude >= other.magnitude {
            Wide::make(self.negative, self.magnitude.sub(other.magnitude))
        } else {
            Wide::make(other.negative, other.magnitude.sub(self.magnitude))
        }
    }

    /// Multiply by `2^n`.
    pub fn shl(self, n: u32) -> Wide {
        Wide::make(self.negative, self.magnitude.shl(n))
    }

    fn signed(self, magnitude: U256) -> Result<i128> {
        ensure!(
            magnitude.hi == 0 && magnitude.lo <= i128::MAX as u128,
            "an orientation number overflows"
        );
        let value = magnitude.lo as i128;
        Ok(if self.negative { -value } else { value })
    }

    /// `self / 2^n` rounded to nearest, ties away from zero (`n >= 1`).
    pub fn round_shr(self, n: u32) -> Result<i128> {
        let half = U256::from_u128(1).shl(n - 1);
        self.signed(self.magnitude.add(half).shr(n))
    }

    /// `self / divisor` rounded to nearest, ties away from zero.
    pub fn div_round(self, divisor: u128) -> Result<i128> {
        let (quotient, remainder) = self.magnitude.div_rem(divisor);
        let up = remainder >= divisor - remainder;
        let quotient = if up {
            quotient.add(U256::from_u128(1))
        } else {
            quotient
        };
        self.signed(quotient)
    }
}

/// `a + b * phi`, exact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Phi {
    pub a: i128,
    pub b: i128,
}

impl Phi {
    pub const ZERO: Phi = Phi { a: 0, b: 0 };

    pub fn new(a: i64, b: i64) -> Phi {
        Phi {
            a: i128::from(a),
            b: i128::from(b),
        }
    }

    pub fn is_zero(self) -> bool {
        self == Phi::ZERO
    }

    pub fn add(self, other: Phi) -> Phi {
        Phi {
            a: self.a + other.a,
            b: self.b + other.b,
        }
    }

    pub fn sub(self, other: Phi) -> Phi {
        Phi {
            a: self.a - other.a,
            b: self.b - other.b,
        }
    }

    /// `(a + b phi)(c + d phi) = (ac + bd) + (ad + bc + bd) phi`, from `phi^2 = phi + 1`.
    pub fn mul(self, other: Phi) -> Phi {
        Phi {
            a: self.a * other.a + self.b * other.b,
            b: self.a * other.b + self.b * other.a + self.b * other.b,
        }
    }
}

/// The dot product of two vectors over `Z[phi]`.
pub fn dot(x: &[Phi; 3], y: &[Phi; 3]) -> Phi {
    (0..3).fold(Phi::ZERO, |sum, i| sum.add(x[i].mul(y[i])))
}

/// The cross product `x * y` of two vectors over `Z[phi]`.
pub fn cross(x: &[Phi; 3], y: &[Phi; 3]) -> [Phi; 3] {
    [
        x[1].mul(y[2]).sub(x[2].mul(y[1])),
        x[2].mul(y[0]).sub(x[0].mul(y[2])),
        x[0].mul(y[1]).sub(x[1].mul(y[0])),
    ]
}

/// `phi * 2^120`, the floor of `(2^120 + floor(sqrt(5 * 2^240))) / 2`: within 2^-120 of the exact
/// golden ratio, and fits an `i128`.
pub fn phi_q120() -> i128 {
    let root_five = U256::from_u128(5).shl(240).isqrt();
    (((1u128 << 120) + root_five) / 2) as i128
}

/// `value * 2^120`, with `phi` taken to `2^-120`: exact in the integer part, one truncation in
/// the `phi` part.
pub fn value_q120(value: Phi) -> Wide {
    Wide::from_i128(value.a)
        .shl(120)
        .add(Wide::mul(value.b, phi_q120()))
}

/// The unit vector along `v`, as three Q60 numbers: the components and the squared length
/// evaluated with `phi` at `2^-120`, an integer square root, one division, rounded to nearest
/// with ties away from zero. `v` must be nonzero.
pub fn unit_q60(v: &[Phi; 3]) -> Result<[i128; 3]> {
    let squared = v.iter().fold(Phi::ZERO, |sum, c| sum.add(c.mul(*c)));
    let squared_q120 = value_q120(squared);
    ensure!(
        !squared_q120.is_negative() && !squared_q120.is_zero(),
        "a zero vector has no direction"
    );
    // sqrt(N) * 2^60.
    let length_q60 = squared_q120.magnitude().isqrt();
    let mut out = [0i128; 3];
    for (slot, component) in out.iter_mut().zip(v) {
        *slot = value_q120(*component).div_round(length_q60)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A slow reference product: shift-and-add over single bits.
    fn slow_mul(a: u128, b: u128) -> U256 {
        let mut sum = U256::ZERO;
        for bit in 0..128 {
            if (b >> bit) & 1 == 1 {
                sum = sum.add(U256::from_u128(a).shl(bit));
            }
        }
        sum
    }

    /// A deterministic generator: splitmix64.
    pub struct Rng(pub u64);
    impl Rng {
        pub fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        pub fn u128(&mut self) -> u128 {
            (u128::from(self.next()) << 64) | u128::from(self.next())
        }
    }

    #[test]
    fn the_widening_multiply_equals_a_slow_reference() {
        let extremes = [
            0u128,
            1,
            2,
            u128::from(u64::MAX),
            u128::from(u64::MAX) + 1,
            u128::MAX,
            u128::MAX - 1,
            1 << 127,
            (1 << 127) - 1,
        ];
        for &a in &extremes {
            for &b in &extremes {
                assert_eq!(U256::widening_mul(a, b), slow_mul(a, b), "{a} * {b}");
            }
        }
        let mut rng = Rng(7);
        for _ in 0..2000 {
            let (a, b) = (rng.u128(), rng.u128() >> (rng.next() % 128));
            assert_eq!(U256::widening_mul(a, b), slow_mul(a, b), "{a} * {b}");
        }
        // (2^128 - 1)^2 = 2^256 - 2^129 + 1.
        let square = U256::widening_mul(u128::MAX, u128::MAX);
        assert_eq!(
            square,
            U256 {
                hi: u128::MAX - 1,
                lo: 1
            }
        );
    }

    #[test]
    fn signed_products_sums_and_roundings() {
        let big = i128::MAX;
        let product = Wide::mul(-big, big);
        assert!(product.is_negative());
        let back = product.add(Wide::mul(big, big));
        assert!(back.is_zero() && !back.is_negative());
        // 2^60 * 2^60 = 2^120; one half ulp of Q60 is a tie that goes away from zero.
        let tie = Wide::from_i128((1 << 59) + (1 << 60) * 3);
        assert_eq!(tie.round_shr(60).unwrap(), 4);
        assert_eq!(
            Wide::from_i128(-((1 << 59) + (1 << 60) * 3))
                .round_shr(60)
                .unwrap(),
            -4
        );
        assert_eq!(Wide::from_i128((1 << 59) - 1).round_shr(60).unwrap(), 0);
        assert_eq!(Wide::from_i128(7).div_round(2).unwrap(), 4);
        assert_eq!(Wide::from_i128(-7).div_round(2).unwrap(), -4);
        assert_eq!(Wide::from_i128(5).div_round(3).unwrap(), 2);
        assert_eq!(Wide::from_i128(4).div_round(3).unwrap(), 1);
        assert!(Wide::mul(big, big).round_shr(1).is_err());
    }

    #[test]
    fn division_and_square_root_against_their_definitions() {
        let mut rng = Rng(11);
        for _ in 0..300 {
            let a = rng.u128();
            let b = rng.u128() | 1;
            let divisor = (rng.u128() >> (rng.next() % 120)) | 1;
            let n = U256::widening_mul(a, b);
            let (q, r) = n.div_rem(divisor);
            assert!(r < divisor);
            // q * divisor + r == n, with q possibly wider than 128 bits.
            let low = U256::widening_mul(q.lo, divisor);
            let high = U256::widening_mul(q.hi, divisor);
            assert_eq!(high.hi, 0);
            let rebuilt = low.add(U256 { hi: high.lo, lo: 0 }).add(U256::from_u128(r));
            assert_eq!(rebuilt, n);
            let root = n.isqrt();
            let below = U256::widening_mul(root, root);
            let above = U256::widening_mul(root + 1, root + 1);
            assert!(below <= n && n < above, "isqrt of {n:?}");
        }
        assert_eq!(U256::ZERO.isqrt(), 0);
        assert_eq!(U256::from_u128(15).isqrt(), 3);
        assert_eq!(U256::from_u128(16).isqrt(), 4);
        assert_eq!(
            U256 {
                hi: u128::MAX,
                lo: u128::MAX
            }
            .isqrt(),
            u128::MAX
        );
    }

    #[test]
    fn the_golden_ratio_arithmetic() {
        // phi^2 = phi + 1, in the ring.
        let phi = Phi::new(0, 1);
        assert_eq!(phi.mul(phi), Phi::new(1, 1));
        // (phi - 1) phi = 1: the inverse of phi is phi - 1.
        assert_eq!(Phi::new(-1, 1).mul(phi), Phi::new(1, 0));
        // (1 + phi)(2 - phi) = 2 - phi + 2 phi - phi^2 = 1.
        assert_eq!(Phi::new(1, 1).mul(Phi::new(2, -1)), Phi::new(1, 0));
        // phi at 2^-120: phi^2 - phi - 1 is within two units of 2^-120 times a few.
        let p = phi_q120();
        let square = Wide::mul(p, p).round_shr(120).unwrap();
        assert!(
            (square - p - (1 << 120)).abs() <= 4,
            "{}",
            square - p - (1 << 120)
        );
        // Dot and cross against hand values: (1, phi, 0) . (phi, -1, 5) = phi - phi + 0 = 0.
        let x = [Phi::new(1, 0), Phi::new(0, 1), Phi::ZERO];
        let y = [Phi::new(0, 1), Phi::new(-1, 0), Phi::new(5, 0)];
        assert!(dot(&x, &y).is_zero());
        // (1, phi, 0) x (phi, -1, 5) = (5 phi, -5, -1 - phi^2) = (5 phi, -5, -2 - phi).
        assert_eq!(
            cross(&x, &y),
            [Phi::new(0, 5), Phi::new(-5, 0), Phi::new(-2, -1)]
        );
        // The cross product is orthogonal to both of its factors.
        let z = cross(&x, &y);
        assert!(dot(&x, &z).is_zero() && dot(&y, &z).is_zero());
        // (1, 1, 1) . (1, 1, 1) = 3; (0, phi-1, phi) squared = (phi-1)^2 + phi^2 = 2 phi^2 - 2 phi + 1 = 3.
        let v = [Phi::ZERO, Phi::new(-1, 1), Phi::new(0, 1)];
        assert_eq!(dot(&v, &v), Phi::new(3, 0));
    }

    #[test]
    fn unit_vectors_are_unit_to_one_unit_of_the_last_place() {
        let one = 1i128 << 60;
        let unit = unit_q60(&[Phi::new(1, 0), Phi::ZERO, Phi::ZERO]).unwrap();
        assert_eq!(unit, [one, 0, 0]);
        let unit = unit_q60(&[Phi::new(0, 0), Phi::new(0, 0), Phi::new(-7, 0)]).unwrap();
        assert_eq!(unit, [0, 0, -one]);
        // (1, 1, 1) / sqrt 3: each component is the Q60 value of 0.57735...
        let third = unit_q60(&[Phi::new(1, 0); 3]).unwrap();
        assert_eq!(third[0], third[1]);
        let norm: i128 = third
            .iter()
            .map(|c| Wide::mul(*c, *c))
            .fold(Wide::ZERO, Wide::add)
            .round_shr(60)
            .unwrap();
        assert!((norm - one).abs() <= 4, "{}", norm - one);
        let v = [Phi::ZERO, Phi::new(-1, 1), Phi::new(0, 1)];
        let u = unit_q60(&v).unwrap();
        let norm: i128 = u
            .iter()
            .map(|c| Wide::mul(*c, *c))
            .fold(Wide::ZERO, Wide::add)
            .round_shr(60)
            .unwrap();
        assert!((norm - one).abs() <= 4);
        assert!(unit_q60(&[Phi::ZERO; 3]).is_err());
    }
}
