//! The one rule that composes placement frames (RT-ARCH-814 step 4b.3c).
//!
//! A frame is "turn by `rotation_udeg`, then move by `offset_mm`", written in the frame of the
//! block that authored it. Frames compose along a chain exactly as positions did before rotation
//! existed: the absolute pose of a cell is the absolute pose of its origin, then its own frame.
//! Every reader of positions (the flat rule `verilog_placement::absolute_frames`, the term track's
//! `normalize::frame_poses`, and through them every consumer) goes through [`Pose::then`], so the
//! two tracks cannot round differently.
//!
//! Units. The offset is whole millimeters (`RT_POSITION_MM`); the turn is whole micro-degrees
//! (`RT_ROTATION_DEG`, the unit of the board property `RT_PLACEMENT`). The axes are the model's:
//! x and z span the floor and y is vertical. A positive turn is counter-clockwise seen from above,
//! about the vertical axis through the cell's own origin: `+x` goes to `-z`, so a point `(x, y, z)`
//! goes to `(x cos t + z sin t, y, -x sin t + z cos t)`.
//!
//! Arithmetic. The translation of a pose is kept exactly enough that nothing is rounded between
//! frames: millimeters scaled by 2^60 in an `i128` (a "Q60" fixed-point number). Sine and cosine
//! are Q60 numbers computed with integer arithmetic only (a Taylor series of an angle in
//! `[0, 90]` degrees; the quadrant is an exact swap and sign change), never the platform `libm`,
//! so every platform gives the same bits. The angles whose sine or cosine is rational (multiples
//! of 30 degrees, Niven's theorem) are exact: `0`, `1/2`, `1`; the Q60 value of `sqrt(3)/2` is the
//! floor of its exact value. All other values carry an error of at most a few units of 2^-60 per
//! series, a millionth of a millionth of a millimeter on a coordinate of a kilometer.
//!
//! Rounding. The final position of a cell is the translation of its pose rounded to the nearest
//! whole millimeter once, half away from zero, after the whole chain is composed. A chain of
//! quarter turns (and a chain with no rotation) never leaves the integers: every product is by
//! `0` or `+-1` and the result is exact, bit for bit the integer sum of the offsets that existed
//! before rotation did.
use anyhow::{ensure, Context, Result};

pub mod exact;
use exact::{Phi, Wide};

/// One full turn in micro-degrees.
pub const FULL_TURN_UDEG: i64 = 360_000_000;
/// A quarter turn in micro-degrees.
pub const QUARTER_TURN_UDEG: i64 = 90_000_000;

/// Fractional bits of the fixed-point numbers.
const FRACTION_BITS: u32 = 60;
const ONE: i128 = 1 << FRACTION_BITS;
const HALF: i128 = ONE / 2;
/// pi, rounded to the nearest multiple of 2^-60.
const PI_Q60: i128 = 3_622_009_729_038_561_421;

/// The largest magnitude of an integer in an authored axis component (`2^20`). With it every
/// product of the exact checks stays far inside the 256-bit intermediates.
pub const MAX_AXIS_INTEGER: i64 = 1 << 20;

/// A 3 x 3 matrix of Q60 numbers, `[row][column]`: the columns are the images of `x`, `y`, `z`.
pub type Matrix = [[i128; 3]; 3];

/// The two axes a frame authors with `RT_ORIENTATION_AXES`, exactly as written: where the cell's
/// own `+x` and `+y` point, in the frame of the authoring block. A component `[a, b]` is the
/// exact number `a + b * phi`, `phi` the golden ratio. `z = x cross y` is derived.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Axes {
    pub x: [[i64; 2]; 3],
    pub y: [[i64; 2]; 3],
}

fn phi_vector(components: &[[i64; 2]; 3]) -> [Phi; 3] {
    components.map(|[a, b]| Phi::new(a, b))
}

/// A vector as authored: components `n` or `{a b}`.
pub fn describe_vector(components: &[[i64; 2]; 3]) -> String {
    let parts: Vec<String> = components
        .iter()
        .map(|[a, b]| {
            if *b == 0 {
                a.to_string()
            } else {
                format!("{{{a} {b}}}")
            }
        })
        .collect();
    format!("{{{}}}", parts.join(" "))
}

impl Axes {
    /// Both vectors are nonzero, every integer is within [`MAX_AXIS_INTEGER`], and the dot
    /// product `x . y` is exactly zero in `Z[phi]` (which is zero only when both of its integers
    /// are, `phi` being irrational). Nothing is adjusted.
    pub fn check(&self) -> Result<()> {
        for (name, vector) in [("x", &self.x), ("y", &self.y)] {
            ensure!(
                vector
                    .iter()
                    .flatten()
                    .all(|n| n.unsigned_abs() <= MAX_AXIS_INTEGER as u64),
                "the {name} axis {} has an integer outside -{MAX_AXIS_INTEGER}..{MAX_AXIS_INTEGER}",
                describe_vector(vector)
            );
            ensure!(
                vector.iter().flatten().any(|n| *n != 0),
                "the {name} axis {} is the zero vector",
                describe_vector(vector)
            );
        }
        let dot = exact::dot(&phi_vector(&self.x), &phi_vector(&self.y));
        ensure!(
            dot.is_zero(),
            "the x axis {} and the y axis {} are not orthogonal: their dot product is {} + {} phi, \
             not zero",
            describe_vector(&self.x),
            describe_vector(&self.y),
            dot.a,
            dot.b
        );
        Ok(())
    }

    /// The frame's matrix: the columns are the unit vectors along `x`, `y` and `z = x cross y`,
    /// each scaled to length one in Q60 (see [`exact::unit_q60`]).
    pub fn matrix(&self) -> Result<Matrix> {
        self.check()?;
        let x = phi_vector(&self.x);
        let y = phi_vector(&self.y);
        let z = exact::cross(&x, &y);
        let columns = [
            exact::unit_q60(&x)?,
            exact::unit_q60(&y)?,
            exact::unit_q60(&z)?,
        ];
        let mut matrix = [[0i128; 3]; 3];
        for (column, unit) in columns.iter().enumerate() {
            for (row, value) in unit.iter().enumerate() {
                matrix[row][column] = *value;
            }
        }
        Ok(matrix)
    }

    /// The axes as authored, for a message: `x {..} y {..}`.
    pub fn describe(&self) -> String {
        format!(
            "x {} y {}",
            describe_vector(&self.x),
            describe_vector(&self.y)
        )
    }
}

/// The frame a cell authors: relative to the block that wrote it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Frame {
    /// Whole millimeters, in the frame of the authoring block.
    pub offset_mm: [i64; 3],
    /// Micro-degrees, counter-clockwise seen from above; any value, reduced modulo a full turn.
    /// Zero when the frame authors `axes`.
    pub rotation_udeg: i64,
    /// A turn in three dimensions (`RT_ORIENTATION_AXES`), instead of `rotation_udeg`.
    pub axes: Option<Axes>,
}

/// Whether `udeg` is a whole number of quarter turns.
pub fn is_quarter_turn(udeg: i64) -> bool {
    udeg.rem_euclid(QUARTER_TURN_UDEG) == 0
}

/// The number of quarter turns (0..4) of a rotation that [`is_quarter_turn`].
pub fn quarter_turns(udeg: i64) -> i64 {
    udeg.rem_euclid(FULL_TURN_UDEG) / QUARTER_TURN_UDEG
}

/// How a pose is turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Orientation {
    /// A turn about the vertical axis only, in micro-degrees in `[0, 360_000_000)`: exactly the
    /// arithmetic that existed before frames turned in three dimensions.
    Yaw(i64),
    /// Any rotation, as a [`Matrix`].
    Matrix(Matrix),
}

impl Orientation {
    /// The orientation at the world origin.
    pub fn at_origin(self) -> Pose {
        Pose {
            orientation: self,
            translation: [0; 3],
        }
    }

    /// The matrix of the orientation.
    pub fn matrix(self) -> Matrix {
        match self {
            Orientation::Matrix(matrix) => matrix,
            Orientation::Yaw(udeg) => yaw_matrix(udeg),
        }
    }
}

/// The matrix of a yaw: `+x` goes to `(cos, 0, -sin)`, `+z` to `(sin, 0, cos)`.
pub fn yaw_matrix(udeg: i64) -> Matrix {
    let (sin, cos) = sin_cos(udeg);
    [[cos, 0, sin], [0, ONE, 0], [-sin, 0, cos]]
}

/// `a * b`, each entry the exact sum of three products rounded once to Q60 (to nearest, ties away
/// from zero). No renormalization: see the header.
pub fn matmul(a: &Matrix, b: &Matrix) -> Result<Matrix> {
    let mut out = [[0i128; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, slot) in row.iter_mut().enumerate() {
            let sum = (0..3).fold(Wide::ZERO, |sum, k| sum.add(Wide::mul(a[i][k], b[k][j])));
            *slot = sum.round_shr(FRACTION_BITS)?;
        }
    }
    Ok(out)
}

/// The absolute transform of a cell: its turn and its translation, unrounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pose {
    orientation: Orientation,
    /// Millimeters times 2^60.
    translation: [i128; 3],
}

impl Pose {
    /// The building: no turn, at the origin.
    pub const ROOT: Pose = Pose {
        orientation: Orientation::Yaw(0),
        translation: [0; 3],
    };

    /// The pose of a cell that authored `frame` in the frame of a block whose pose is `self`.
    ///
    /// A chain of frames that only turn about the vertical axis never leaves [`Orientation::Yaw`]
    /// and runs the arithmetic of `then_yaw`, unchanged since before frames turned in three
    /// dimensions.
    pub fn then(self, frame: Frame) -> Result<Pose> {
        match (self.orientation, frame.axes) {
            (Orientation::Yaw(turn), None) => self.then_yaw(turn, frame),
            _ => self.then_general(frame),
        }
    }

    fn then_yaw(self, turn: i64, frame: Frame) -> Result<Pose> {
        let overflow = || "RT_POSITION_MM sum overflows";
        let moved = yaw_offset_q60(turn, frame.offset_mm)?;
        let mut translation = [0i128; 3];
        for axis in 0..3 {
            translation[axis] = self.translation[axis]
                .checked_add(moved[axis])
                .with_context(overflow)?;
        }
        Ok(Pose {
            orientation: Orientation::Yaw(
                (turn + frame.rotation_udeg.rem_euclid(FULL_TURN_UDEG)).rem_euclid(FULL_TURN_UDEG),
            ),
            translation,
        })
    }

    /// Either side turns in three dimensions: the orientation is a matrix from here on, the
    /// offset is turned by the matrix of the block (nine exact products), and the new matrix is
    /// the product of the block's and the frame's, rounded once per entry.
    fn then_general(self, frame: Frame) -> Result<Pose> {
        let overflow = || "RT_POSITION_MM sum overflows";
        let outer = self.orientation.matrix();
        let offset = frame.offset_mm.map(i128::from);
        let mut translation = [0i128; 3];
        for (axis, slot) in translation.iter_mut().enumerate() {
            let mut moved = 0i128;
            for (column, value) in offset.iter().enumerate() {
                moved = value
                    .checked_mul(outer[axis][column])
                    .and_then(|product| moved.checked_add(product))
                    .with_context(overflow)?;
            }
            *slot = self.translation[axis]
                .checked_add(moved)
                .with_context(overflow)?;
        }
        let inner = match frame.axes {
            Some(axes) => {
                ensure!(
                    frame.rotation_udeg == 0,
                    "a frame authors both a rotation and orientation axes"
                );
                Some(axes.matrix()?)
            }
            None if frame.rotation_udeg.rem_euclid(FULL_TURN_UDEG) == 0 => None,
            None => Some(yaw_matrix(frame.rotation_udeg)),
        };
        let orientation = match inner {
            Some(inner) => matmul(&outer, &inner)?,
            None => outer,
        };
        Ok(Pose {
            orientation: Orientation::Matrix(orientation),
            translation,
        })
    }

    /// Express this pose in the coordinates of an enclosing scope.
    #[cfg(feature = "verilog")]
    pub(crate) fn relative_to(self, scope: Pose) -> Result<Pose> {
        if scope == Pose::ROOT {
            return Ok(self);
        }
        let outer = scope.orientation.matrix();
        let inverse: Matrix = std::array::from_fn(|i| std::array::from_fn(|j| outer[j][i]));
        let mut offset = [0; 3];
        for (i, value) in offset.iter_mut().enumerate() {
            *value = self.translation[i]
                .checked_sub(scope.translation[i])
                .context("RT_POSITION_MM difference overflows")?;
        }
        let mut translation = [0; 3];
        for (axis, value) in translation.iter_mut().enumerate() {
            let dot = (0..3).fold(Wide::ZERO, |sum, i| {
                sum.add(Wide::mul(inverse[axis][i], offset[i]))
            });
            *value = dot.round_shr(FRACTION_BITS)?;
        }
        let orientation = match (self.orientation, scope.orientation) {
            (Orientation::Yaw(inner), Orientation::Yaw(outer)) => {
                Orientation::Yaw((inner - outer).rem_euclid(FULL_TURN_UDEG))
            }
            (inner, outer) if inner == outer => Orientation::Yaw(0),
            (inner, _) => Orientation::Matrix(matmul(&inverse, &inner.matrix())?),
        };
        Ok(Pose {
            orientation,
            translation,
        })
    }

    /// How the pose is turned.
    pub fn orientation(self) -> Orientation {
        self.orientation
    }

    /// The turn in `[0, 360_000_000)` micro-degrees when the orientation is a yaw, `None` when a
    /// frame turned it in three dimensions.
    pub fn yaw_udeg(self) -> Option<i64> {
        match self.orientation {
            Orientation::Yaw(udeg) => Some(udeg),
            Orientation::Matrix(_) => None,
        }
    }

    /// The turn in `[0, 360_000_000)` micro-degrees of a yaw pose; zero for a pose turned in
    /// three dimensions (use [`Pose::yaw_udeg`] or [`Pose::orientation`] to tell them apart).
    pub fn rotation_udeg(self) -> i64 {
        self.yaw_udeg().unwrap_or(0)
    }

    /// The nine entries of the matrix, row-major, when the orientation is not a yaw.
    pub fn matrix_entries(self) -> Option<[i128; 9]> {
        match self.orientation {
            Orientation::Yaw(_) => None,
            Orientation::Matrix(m) => Some([
                m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2],
            ]),
        }
    }

    /// The exact world X coordinate in Q60 millimetres.
    pub fn x_q60(self) -> i128 {
        self.translation[0]
    }

    /// The translation rounded once to whole millimeters, half away from zero.
    pub fn position_mm(self) -> Result<[i64; 3]> {
        let mut out = [0i64; 3];
        for (slot, value) in out.iter_mut().zip(self.translation) {
            *slot = round_position_mm(value)?;
        }
        Ok(out)
    }
}

/// Rotate a millimetre displacement by a yaw and keep its Q60 precision.
fn yaw_offset_q60(turn: i64, offset_mm: [i64; 3]) -> Result<[i128; 3]> {
    let (sin, cos) = sin_cos(turn);
    let [x, y, z] = offset_mm.map(i128::from);
    let overflow = || "RT_POSITION_MM sum overflows";
    let dot = |a: i128, b: i128, c: i128, d: i128| -> Option<i128> {
        a.checked_mul(b)?.checked_add(c.checked_mul(d)?)
    };
    Ok([
        dot(x, cos, z, sin).with_context(overflow)?,
        y.checked_mul(ONE).with_context(overflow)?,
        dot(z, cos, -x, sin).with_context(overflow)?,
    ])
}

/// Round an accumulated Q60 position once to whole millimetres.
pub fn round_position_mm(value: i128) -> Result<i64> {
    let magnitude = (value.unsigned_abs() + HALF as u128) >> FRACTION_BITS;
    i128::try_from(magnitude)
        .ok()
        .map(|m| if value < 0 { -m } else { m })
        .and_then(|r| i64::try_from(r).ok())
        .context("RT_POSITION_MM sum overflows")
}

/// `a * b` of two Q60 numbers, rounded half away from zero.
fn mul(a: i128, b: i128) -> i128 {
    let product = a * b;
    if product >= 0 {
        (product + HALF) >> FRACTION_BITS
    } else {
        -((-product + HALF) >> FRACTION_BITS)
    }
}

/// `a / divisor`, rounded half away from zero.
fn div(a: i128, divisor: i128) -> i128 {
    if a >= 0 {
        (a + divisor / 2) / divisor
    } else {
        -((-a + divisor / 2) / divisor)
    }
}

/// Sine and cosine of an angle in `[0, 90)` degrees, Q60.
fn base_sin_cos(udeg: i64) -> (i128, i128) {
    // sqrt(3)/2 as the floor of the exact value: isqrt(3 * 2^118) = floor(sqrt(3) / 2 * 2^60).
    let half_root_three = (3u128 << 118).isqrt() as i128;
    match udeg {
        0 => (0, ONE),
        30_000_000 => (HALF, half_root_three),
        60_000_000 => (half_root_three, HALF),
        _ => {
            let x = div(i128::from(udeg) * PI_Q60, 180_000_000);
            let x2 = mul(x, x);
            // sin x = x - x^3/3! + x^5/5! ...; cos x = 1 - x^2/2! + x^4/4! ...
            let mut sin = x;
            let mut term = x;
            let mut k = 1;
            while term != 0 {
                term = -div(mul(term, x2), (2 * k) * (2 * k + 1));
                sin += term;
                k += 1;
            }
            let mut cos = ONE;
            let mut term = ONE;
            let mut k = 1;
            while term != 0 {
                term = -div(mul(term, x2), (2 * k - 1) * (2 * k));
                cos += term;
                k += 1;
            }
            (sin, cos)
        }
    }
}

/// Sine and cosine of `udeg` micro-degrees (any value), as Q60 numbers. Exact for quarter turns
/// and for multiples of 30 degrees where the value is rational.
pub fn sin_cos(udeg: i64) -> (i128, i128) {
    let angle = udeg.rem_euclid(FULL_TURN_UDEG);
    let (sin, cos) = base_sin_cos(angle % QUARTER_TURN_UDEG);
    match angle / QUARTER_TURN_UDEG {
        0 => (sin, cos),
        1 => (cos, -sin),
        2 => (-sin, -cos),
        _ => (-cos, sin),
    }
}

/// `sin` or `cos` of [`sin_cos`] as a float, for tests and diagnostics only.
pub fn q60_to_f64(value: i128) -> f64 {
    value as f64 / ONE as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(offset_mm: [i64; 3], degrees: f64) -> Frame {
        Frame {
            offset_mm,
            rotation_udeg: (degrees * 1e6).round() as i64,
            axes: None,
        }
    }

    #[test]
    fn rotation_free_chains_are_the_integer_sums() {
        let pose = Pose::ROOT
            .then(at([1000, 20, -300], 0.0))
            .unwrap()
            .then(at([-7, 5, 9], 0.0))
            .unwrap();
        assert_eq!(pose.position_mm().unwrap(), [993, 25, -291]);
        assert_eq!(pose.rotation_udeg(), 0);
    }

    #[test]
    fn a_quarter_turn_is_an_exact_swap_and_sign_change() {
        // +x goes to -z, counter-clockwise seen from above.
        let turned = Pose::ROOT.then(at([0, 0, 0], 90.0)).unwrap();
        let p = turned.then(at([1000, 5, 0], 0.0)).unwrap();
        assert_eq!(p.position_mm().unwrap(), [0, 5, -1000]);
        let p = turned.then(at([0, 0, 1000], 0.0)).unwrap();
        assert_eq!(p.position_mm().unwrap(), [1000, 0, 0]);
        let half = Pose::ROOT.then(at([0, 0, 0], 180.0)).unwrap();
        assert_eq!(
            half.then(at([300, 1, 700], 0.0))
                .unwrap()
                .position_mm()
                .unwrap(),
            [-300, 1, -700]
        );
        let three = Pose::ROOT.then(at([0, 0, 0], -90.0)).unwrap();
        assert_eq!(three.rotation_udeg(), 270_000_000);
        assert_eq!(
            three
                .then(at([1000, 0, 0], 0.0))
                .unwrap()
                .position_mm()
                .unwrap(),
            [0, 0, 1000]
        );
    }

    #[test]
    fn four_quarter_turns_are_the_identity() {
        let mut pose = Pose::ROOT;
        for _ in 0..4 {
            pose = pose.then(at([123, 4, -56], 90.0)).unwrap();
        }
        assert_eq!(pose.rotation_udeg(), 0);
        // Each frame moves by its offset in the frame of the one before: the four offsets are
        // the same vector turned by 0, 90, 180 and 270 degrees, which sum to zero in the plane.
        assert_eq!(pose.position_mm().unwrap(), [0, 16, 0]);
        let identity = Pose::ROOT
            .then(at([0, 0, 0], 90.0))
            .unwrap()
            .then(at([0, 0, 0], 90.0))
            .unwrap()
            .then(at([0, 0, 0], 90.0))
            .unwrap()
            .then(at([0, 0, 0], 90.0))
            .unwrap();
        assert_eq!(identity, Pose::ROOT);
    }

    #[test]
    fn a_rotated_frame_under_a_rotated_frame_adds_the_angles() {
        let outer = Pose::ROOT.then(at([1000, 0, 0], 22.5)).unwrap();
        let inner = outer.then(at([0, 0, 0], 22.5)).unwrap();
        assert_eq!(inner.rotation_udeg(), 45_000_000);
        // 45 + 45 degrees is exactly a quarter turn, whatever the path.
        let quarter = inner.then(at([0, 0, 0], 45.0)).unwrap();
        assert_eq!(quarter.rotation_udeg(), 90_000_000);
        // The same pose composed from one frame of the summed angle.
        let direct = Pose::ROOT
            .then(at([1000, 0, 0], 22.5))
            .unwrap()
            .then(at([0, 0, 0], 67.5))
            .unwrap();
        assert_eq!(direct.rotation_udeg(), quarter.rotation_udeg());
    }

    #[test]
    fn rotation_then_translation_in_the_parent_frame() {
        // A frame turned by 90 degrees at (100, 0, 0), holding a cell at (10, 0, 0) of its own:
        // the cell sits at (100, 0, 0) + R(90) (10, 0, 0) = (100, 0, -10).
        let p = Pose::ROOT
            .then(at([100, 0, 0], 90.0))
            .unwrap()
            .then(at([10, 0, 0], 0.0))
            .unwrap();
        assert_eq!(p.position_mm().unwrap(), [100, 0, -10]);
        // The frame's own translation is not turned by its own rotation.
        let p = Pose::ROOT.then(at([100, 0, 0], 90.0)).unwrap();
        assert_eq!(p.position_mm().unwrap(), [100, 0, 0]);
    }

    /// The point (R, 0) of a frame turned by `k * 22.5` degrees, R = 1_000_000 mm: the closed
    /// forms `R cos` and `-R sin`, rounded half away from zero, as fixed integers. Computed
    /// outside the program from the exact values (R cos(22.5 k) = 1e6 * sqrt(2 +- sqrt(2)) / 2
    /// and so on); no row is near a tie.
    #[test]
    fn the_angles_of_a_ring_give_fixed_integers() {
        let expected: [[i64; 2]; 16] = [
            [1_000_000, 0],
            [923_880, -382_683],
            [707_107, -707_107],
            [382_683, -923_880],
            [0, -1_000_000],
            [-382_683, -923_880],
            [-707_107, -707_107],
            [-923_880, -382_683],
            [-1_000_000, 0],
            [-923_880, 382_683],
            [-707_107, 707_107],
            [-382_683, 923_880],
            [0, 1_000_000],
            [382_683, 923_880],
            [707_107, 707_107],
            [923_880, 382_683],
        ];
        for (k, want) in expected.iter().enumerate() {
            let pose = Pose::ROOT
                .then(Frame {
                    offset_mm: [0; 3],
                    rotation_udeg: k as i64 * 22_500_000,
                    axes: None,
                })
                .unwrap()
                .then(at([1_000_000, 0, 0], 0.0))
                .unwrap();
            let got = pose.position_mm().unwrap();
            assert_eq!([got[0], got[2]], *want, "step {k}");
            assert_eq!(got[1], 0);
        }
    }

    #[test]
    fn the_series_agrees_with_the_float_functions_and_is_a_unit_circle() {
        for udeg in (0..FULL_TURN_UDEG).step_by(777_777) {
            let (s, c) = sin_cos(udeg);
            let radians = udeg as f64 / 1e6 * std::f64::consts::PI / 180.0;
            assert!((q60_to_f64(s) - radians.sin()).abs() < 1e-14, "{udeg}");
            assert!((q60_to_f64(c) - radians.cos()).abs() < 1e-14, "{udeg}");
            let norm = mul(s, s) + mul(c, c);
            assert!((norm - ONE).abs() < 64, "{udeg}: {}", norm - ONE);
        }
    }

    #[test]
    fn multiples_of_thirty_degrees_are_exact_where_rational() {
        // 30 degrees: sin = 1/2 exactly, so 1001 mm turns to a tie that rounds away from zero.
        let p = Pose::ROOT
            .then(at([0, 0, 0], 30.0))
            .unwrap()
            .then(at([0, 0, 1001], 0.0))
            .unwrap();
        // x = z sin 30 = 500.5 -> 501 (half away from zero); z = z cos 30 = 866.9 -> 867.
        assert_eq!(p.position_mm().unwrap(), [501, 0, 867]);
        let p = Pose::ROOT
            .then(at([0, 0, 0], -30.0))
            .unwrap()
            .then(at([0, 0, 1001], 0.0))
            .unwrap();
        assert_eq!(p.position_mm().unwrap(), [-501, 0, 867]);
        let p = Pose::ROOT
            .then(at([0, 0, 0], 150.0))
            .unwrap()
            .then(at([1001, 0, 0], 0.0))
            .unwrap();
        // x = 1001 cos 150 = -866.9; z = -1001 sin 150 = -500.5 -> -501.
        assert_eq!(p.position_mm().unwrap(), [-867, 0, -501]);
    }

    #[test]
    fn rounding_is_once_at_the_end_of_the_chain() {
        // Two frames each turned by 45 degrees, each holding 1 mm: rounding after each frame
        // would give 1 and then 1; the exact chain is 1 + R(45)(1, 0, 0) = (1.7071, 0, -0.7071).
        let p = Pose::ROOT
            .then(at([1, 0, 0], 45.0))
            .unwrap()
            .then(at([1, 0, 0], 0.0))
            .unwrap();
        assert_eq!(p.position_mm().unwrap(), [2, 0, -1]);
        let near = Pose::ROOT
            .then(at([0, 0, 0], 45.0))
            .unwrap()
            .then(at([10, 0, 0], 0.0))
            .unwrap()
            .then(at([0, 0, 0], 0.0))
            .unwrap();
        // 10 cos 45 = 7.07 -> 7, -10 sin 45 = -7.07 -> -7.
        assert_eq!(near.position_mm().unwrap(), [7, 0, -7]);
    }
}

#[cfg(test)]
mod orientation_tests {
    use super::*;
    use std::collections::BTreeMap;

    /// splitmix64, so the random chains are the same on every platform.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
        fn signed(&mut self, bound: i64) -> i64 {
            self.below(2 * bound as u64 + 1) as i64 - bound
        }
    }

    fn axes(x: [[i64; 2]; 3], y: [[i64; 2]; 3]) -> Axes {
        Axes { x, y }
    }

    /// The identity as authored axes: the pose becomes a matrix and stays the identity exactly.
    fn identity() -> Axes {
        axes([[1, 0], [0, 0], [0, 0]], [[0, 0], [1, 0], [0, 0]])
    }

    /// The 72 degree turn about the icosahedron vertex (0, 1, phi): its columns, scaled by 2.
    /// Each column is `(a + b phi)` in every component and has squared length exactly 4.
    fn five_fold() -> Axes {
        axes([[-1, 1], [0, 1], [-1, 0]], [[0, -1], [1, 0], [-1, 1]])
    }

    /// The 120 degree turn about (1, 1, 1): `(x, y, z)` goes to `(y, z, x)`.
    fn three_fold() -> Axes {
        axes([[0, 0], [0, 0], [1, 0]], [[1, 0], [0, 0], [0, 0]])
    }

    /// Exactly orthogonal axes of unequal lengths, one of them through `phi`.
    fn assorted(pick: u64) -> Axes {
        match pick % 4 {
            0 => axes([[1, 0], [2, 0], [2, 0]], [[2, 0], [1, 0], [-2, 0]]),
            1 => axes([[2, 0], [-2, 0], [1, 0]], [[1, 0], [2, 0], [2, 0]]),
            2 => axes([[2, 0], [3, 0], [6, 0]], [[3, 0], [-6, 0], [2, 0]]),
            _ => axes([[0, 0], [0, 1], [1, 0]], [[0, 0], [1, 0], [0, -1]]),
        }
    }

    fn random_yaw_frame(rng: &mut Rng) -> Frame {
        let mut udeg;
        loop {
            udeg = rng.below(FULL_TURN_UDEG as u64) as i64;
            if udeg % 30_000_000 != 0 {
                break;
            }
        }
        Frame {
            offset_mm: [
                rng.signed(10_000_000),
                rng.signed(10_000_000),
                rng.signed(10_000_000),
            ],
            rotation_udeg: udeg,
            axes: None,
        }
    }

    fn flat(m: &Matrix) -> [i128; 9] {
        [
            m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2],
        ]
    }

    fn unflat(e: &[i128; 9]) -> Matrix {
        [[e[0], e[1], e[2]], [e[3], e[4], e[5]], [e[6], e[7], e[8]]]
    }

    #[test]
    fn a_yaw_chain_through_the_matrix_path_rounds_to_the_same_millimeters() {
        let mut rng = Rng(820);
        let mut worst = 0i128;
        for chain in 0..1000 {
            let depth = 1 + rng.below(8) as usize;
            let frames: Vec<Frame> = (0..depth).map(|_| random_yaw_frame(&mut rng)).collect();
            let mut yaw = Pose::ROOT;
            let mut matrix = Pose::ROOT
                .then(Frame {
                    axes: Some(identity()),
                    ..Frame::default()
                })
                .unwrap();
            assert!(matrix.yaw_udeg().is_none());
            for frame in &frames {
                yaw = yaw.then(*frame).unwrap();
                matrix = matrix.then(*frame).unwrap();
            }
            assert!(
                yaw.yaw_udeg().is_some(),
                "a yaw chain never leaves the yaw form"
            );
            assert_eq!(
                yaw.position_mm().unwrap(),
                matrix.position_mm().unwrap(),
                "chain {chain}: {frames:?}"
            );
            // The matrices agree to a few units of the last place per frame.
            let want = yaw_matrix(yaw.rotation_udeg());
            let got = matrix.matrix_entries().unwrap();
            for row in 0..3 {
                for column in 0..3 {
                    worst = worst.max((want[row][column] - got[row * 3 + column]).abs());
                }
            }
        }
        eprintln!("yaw against matrix orientation, worst: {worst} units of 2^-60");
        assert!(
            worst <= 8 * 8,
            "the yaw and matrix orientations differ by {worst} units of 2^-60"
        );
    }

    /// `M^T M - I`, the largest entry in units of 2^-60.
    fn orthogonality_error(entries: [i128; 9]) -> i128 {
        let m = |r: usize, c: usize| entries[r * 3 + c];
        let mut worst = 0;
        for i in 0..3 {
            for j in 0..3 {
                let sum = (0..3).fold(exact::Wide::ZERO, |sum, k| {
                    sum.add(exact::Wide::mul(m(k, i), m(k, j)))
                });
                let value = sum.round_shr(FRACTION_BITS).unwrap();
                let want = if i == j { ONE } else { 0 };
                worst = worst.max((value - want).abs());
            }
        }
        worst
    }

    #[test]
    fn products_of_general_frames_stay_orthogonal_within_the_stated_bound() {
        // Each frame adds at most 3 * 2^-61 of rounding to the entries of a product (nine entries,
        // half a unit of 2^-60 each, as a Frobenius norm 1.5 units) and at most the same to its
        // own matrix, so after k general frames an entry is within 3 k units of 2^-60 of the exact
        // rotation (rotations do not amplify an error, they only add). M^T M - I is twice that at
        // most: 6 k units. A yaw frame adds the few units of its series (at most 8) in place of
        // the authored matrix's 3.
        let mut rng = Rng(7);
        let mut worst = 0f64;
        for _ in 0..1000 {
            let depth = 1 + rng.below(8) as usize;
            let mut pose = Pose::ROOT;
            let mut budget = 0i128;
            for _ in 0..depth {
                let frame = match rng.below(4) {
                    0 => random_yaw_frame(&mut rng),
                    1 => Frame {
                        axes: Some(five_fold()),
                        offset_mm: [rng.signed(10_000_000), 0, 0],
                        ..Frame::default()
                    },
                    2 => Frame {
                        axes: Some(three_fold()),
                        ..Frame::default()
                    },
                    _ => Frame {
                        axes: Some(assorted(rng.next())),
                        offset_mm: [0, rng.signed(10_000_000), 0],
                        ..Frame::default()
                    },
                };
                budget += if frame.axes.is_some() { 6 } else { 16 };
                pose = pose.then(frame).unwrap();
            }
            let Some(entries) = pose.matrix_entries() else {
                continue;
            };
            let error = orthogonality_error(entries);
            worst = worst.max(error as f64 / budget as f64);
            assert!(
                error <= budget,
                "M^T M - I is {error} units of 2^-60 after {depth} frames"
            );
        }
        eprintln!("worst orthogonality error over its budget: {worst}");
    }

    #[test]
    fn invalid_axes_are_refused_exactly() {
        // Not orthogonal: dot = 1.
        let bad = axes([[1, 0], [0, 0], [0, 0]], [[1, 0], [1, 0], [0, 0]]);
        let message = bad.check().unwrap_err().to_string();
        assert!(message.contains("not orthogonal"), "{message}");
        assert!(
            message.contains("{1 0 0}") && message.contains("{1 1 0}"),
            "{message}"
        );
        // Off by one unit of phi only: dot = phi, not zero.
        let near = axes([[0, 1], [1, 0], [0, 0]], [[1, 0], [0, 0], [0, 0]]);
        assert!(near.check().is_err());
        // Orthogonal through phi: phi * 1 + (-1) * phi = 0.
        let good = axes([[0, 1], [-1, 0], [0, 0]], [[1, 0], [0, 1], [0, 0]]);
        good.check().unwrap();
        // Orthogonal only because phi^2 = phi + 1: (phi, 1, 0) . (phi - 1, -1, 0)
        // = phi^2 - phi - 1 = 0.
        let squared = axes([[0, 1], [1, 0], [0, 0]], [[-1, 1], [-1, 0], [0, 0]]);
        squared.check().unwrap();
        let zero = axes([[0, 0], [0, 0], [0, 0]], [[0, 0], [1, 0], [0, 0]]);
        assert!(zero
            .check()
            .unwrap_err()
            .to_string()
            .contains("zero vector"));
        let huge = axes(
            [[MAX_AXIS_INTEGER + 1, 0], [0, 0], [0, 0]],
            [[0, 0], [1, 0], [0, 0]],
        );
        assert!(huge.check().is_err());
        // A pose never forms from invalid axes.
        let frame = Frame {
            axes: Some(bad),
            ..Frame::default()
        };
        assert!(Pose::ROOT.then(frame).is_err());
        // Both a rotation and axes on one frame.
        let both = Frame {
            axes: Some(identity()),
            rotation_udeg: 1,
            ..Frame::default()
        };
        assert!(Pose::ROOT.then(both).is_err());
    }

    #[test]
    fn axes_name_the_images_of_x_and_y_and_z_is_their_cross_product() {
        // x to (0, 1, 0), y to (0, 0, 1): z to x cross y = (1, 0, 0). A point (a, b, c) of the
        // cell goes to a (0, 1, 0) + b (0, 0, 1) + c (1, 0, 0) = (c, a, b).
        let frame = Frame {
            axes: Some(axes([[0, 0], [1, 0], [0, 0]], [[0, 0], [0, 0], [1, 0]])),
            ..Frame::default()
        };
        let placed = Pose::ROOT
            .then(frame)
            .unwrap()
            .then(Frame {
                offset_mm: [10, 20, 30],
                ..Frame::default()
            })
            .unwrap();
        assert_eq!(placed.position_mm().unwrap(), [30, 10, 20]);
        // A quarter yaw is the same orientation in either form: x goes to -z, z to +x.
        let by_axes = Pose::ROOT
            .then(Frame {
                axes: Some(axes([[0, 0], [0, 0], [-1, 0]], [[0, 0], [1, 0], [0, 0]])),
                ..Frame::default()
            })
            .unwrap();
        assert_eq!(
            by_axes.matrix_entries().unwrap(),
            flat(&yaw_matrix(90_000_000))
        );
        // The normalizing rounds to nearest: (3, 0, 4) / 5 is 0.6 and 0.8 of 2^60.
        let m = axes([[3, 0], [0, 0], [4, 0]], [[0, 0], [1, 0], [0, 0]])
            .matrix()
            .unwrap();
        assert_eq!(m[0][0], 691_752_902_764_108_186);
        assert_eq!(m[2][0], 922_337_203_685_477_581);
    }

    /// The 60 rotations of the icosahedron, from two generators authored as axes: closure at 60
    /// under composition, every element's inverse, the element orders, and the exact entries
    /// `(a + b phi) / 2`.
    #[test]
    fn the_icosahedral_group_closes_at_sixty_from_authored_axes() {
        let generators = [five_fold(), three_fold()];
        // 2^-45: far above the accumulated error, far below the gap between two elements.
        let tolerance = 1i128 << 15;
        let same =
            |a: &[i128; 9], b: &[i128; 9]| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tolerance);
        let start = Pose::ROOT
            .then(Frame {
                axes: Some(identity()),
                ..Frame::default()
            })
            .unwrap();
        let mut elements: Vec<(Pose, usize)> = vec![(start, 1)];
        let mut next = 0;
        while next < elements.len() {
            let (pose, depth) = elements[next];
            next += 1;
            for generator in &generators {
                let product = pose
                    .then(Frame {
                        axes: Some(*generator),
                        ..Frame::default()
                    })
                    .unwrap();
                let entries = product.matrix_entries().unwrap();
                if !elements
                    .iter()
                    .any(|(e, _)| same(&e.matrix_entries().unwrap(), &entries))
                {
                    elements.push((product, depth + 1));
                }
            }
            assert!(elements.len() <= 60, "the set does not close at 60");
        }
        assert_eq!(elements.len(), 60);
        // Every entry is (a + b phi) / 2 for small integers; its error against that exact Q60
        // value, per frame composed.
        let phi = exact::phi_q120();
        let exact_entry = |a: i128, b: i128| -> i128 {
            exact::Wide::from_i128(a)
                .shl(120)
                .add(exact::Wide::mul(b, phi))
                .round_shr(61)
                .unwrap()
        };
        let mut worst = 0f64;
        for (pose, depth) in &elements {
            for entry in pose.matrix_entries().unwrap() {
                let error = (-4i128..=4)
                    .flat_map(|a| (-4i128..=4).map(move |b| (a, b)))
                    .map(|(a, b)| (entry - exact_entry(a, b)).abs())
                    .min()
                    .unwrap();
                assert!(
                    error <= tolerance,
                    "an entry is not (a + b phi) / 2: {entry}"
                );
                // The bound is 3 k units of 2^-60 for k frames.
                worst = worst.max(error as f64 / *depth as f64);
            }
        }
        eprintln!("worst entry error per frame composed: {worst} units of 2^-60");
        assert!(worst <= 2.0, "entries are within k * 2^-59 of exact");
        // Every element's transpose is in the set and composes with it to the identity.
        let mut orders: BTreeMap<usize, usize> = BTreeMap::new();
        for (pose, depth) in &elements {
            let m = unflat(&pose.matrix_entries().unwrap());
            let t: Matrix = [
                [m[0][0], m[1][0], m[2][0]],
                [m[0][1], m[1][1], m[2][1]],
                [m[0][2], m[1][2], m[2][2]],
            ];
            let product = flat(&matmul(&m, &t).unwrap());
            let identity_entries = [ONE, 0, 0, 0, ONE, 0, 0, 0, ONE];
            for (got, want) in product.iter().zip(identity_entries) {
                assert!((got - want).abs() <= 6 * *depth as i128);
            }
            assert!(
                elements
                    .iter()
                    .any(|(e, _)| same(&e.matrix_entries().unwrap(), &flat(&t))),
                "the inverse is in the set"
            );
            let mut power = m;
            let mut order = 1;
            while !same(&flat(&power), &identity_entries) {
                power = matmul(&power, &m).unwrap();
                order += 1;
                assert!(order <= 5);
            }
            *orders.entry(order).or_default() += 1;
        }
        assert_eq!(orders, BTreeMap::from([(1, 1), (2, 15), (3, 20), (5, 24)]));
    }
}
