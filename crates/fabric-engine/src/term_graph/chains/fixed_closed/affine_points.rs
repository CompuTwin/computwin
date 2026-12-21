//! A fixed coordinate column over a short, ordered mixed-radix domain.

pub(in crate::term_graph::chains) const BLOCK_LENGTH: usize = 1 << u8::BITS;

#[derive(Clone, Copy, Debug, Default)]
struct Digit {
    step: i16,
    mask: u8,
    shift: u8,
}

impl Digit {
    fn at(self, index: u8) -> i64 {
        i64::from((index & self.mask) >> self.shift) * i64::from(self.step)
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::term_graph) struct PointColumn {
    base: i16,
    digits: [Digit; 2],
}

impl PointColumn {
    pub(super) fn fit(base: i64, samples: [i64; u8::BITS as usize]) -> Option<Self> {
        let mut digits = [Digit::default(); 2];
        let mut count = 0;
        let mut previous_step = 0i64;
        for (bit, sample) in samples.into_iter().enumerate() {
            let step = sample.checked_sub(base)?;
            if step != 0 {
                if previous_step.checked_mul(2) == Some(step) {
                    digits[count - 1].mask |= 1 << bit;
                } else {
                    *digits.get_mut(count)? = Digit {
                        step: step.try_into().ok()?,
                        mask: 1 << bit,
                        shift: bit as u8,
                    };
                    count += 1;
                }
            }
            previous_step = step;
        }
        Some(Self {
            base: base.try_into().ok()?,
            digits,
        })
    }

    pub(super) fn at(self, index: u8) -> i64 {
        i64::from(self.base) + self.digits[0].at(index) + self.digits[1].at(index)
    }

    pub(super) fn alternates(self) -> bool {
        self.digits[0].mask == 1 && self.digits[0].step != 0 && self.digits[1].step == 0
    }

    pub(super) fn bounds(self) -> (i64, i64) {
        self.digits.iter().fold(
            (i64::from(self.base), i64::from(self.base)),
            |(lo, hi), digit| {
                let extent = digit.at(u8::MAX);
                (lo + extent.min(0), hi + extent.max(0))
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interleaved_signed_progressions_fit_two_independent_digits() {
        let value = |ordinal: u8| -120 + 3 * i64::from(ordinal & 3) - 9 * i64::from(ordinal >> 4);
        let column =
            PointColumn::fit(value(0), std::array::from_fn(|bit| value(1 << bit))).unwrap();
        for ordinal in 0..=u8::MAX {
            assert_eq!(column.at(ordinal), value(ordinal));
        }
        assert_eq!(column.bounds(), (-255, -111));
        assert!(PointColumn::fit(0, [1, 0, 1, 0, 1, 0, 0, 0]).is_none());
    }
}
