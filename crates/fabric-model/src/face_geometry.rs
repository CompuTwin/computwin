//! RT-ARCH-807: authored rack and device face geometry.
//!
//! These are the persisted facts a connector position is derived from. They
//! are authored, never assumed: a rack without a facing or a U pitch, or a
//! port without an offset, has no derived position and stays unassessed.
//!
//! The frame is one rule for every rack and device:
//!
//! - a rack position (`RT_POSITION_MM`) is the floor-level center of the
//!   rack's width x depth footprint;
//! - a rack's `facing` is the horizontal world axis direction its front
//!   faces; its rear faces the opposite direction;
//! - U1 is the bottom unit; the bottom of U1 sits `u_origin_nm` above the
//!   rack floor and each U is `u_pitch_nm` tall;
//! - a device is centered across the rack width and its faces lie in the
//!   rack's front and rear planes (half the depth from the center);
//! - a port offset is measured on the face seen from outside: `x_nm` is to the
//!   viewer's right of the face center and `y_nm` is above the bottom of the
//!   device's rack-U slot.

use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

/// The horizontal world direction a rack's front faces. World x/z are the
/// floor plane and y is vertical. Authored on a row it is relative to the row's own frame; the
/// persisted facing of a rack is the world direction, which a quarter-turned placement frame
/// turns (`turned`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RackFacing {
    #[serde(rename = "+x")]
    PlusX,
    #[serde(rename = "-x")]
    MinusX,
    #[serde(rename = "+z")]
    PlusZ,
    #[serde(rename = "-z")]
    MinusZ,
}

impl RackFacing {
    /// The authored spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PlusX => "+x",
            Self::MinusX => "-x",
            Self::PlusZ => "+z",
            Self::MinusZ => "-z",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "+x" => Self::PlusX,
            "-x" => Self::MinusX,
            "+z" => Self::PlusZ,
            "-z" => Self::MinusZ,
            _ => return None,
        })
    }

    /// The facing after the rack is turned counter-clockwise, seen from above, by `quarters`
    /// quarter turns about the vertical axis (RT-ARCH-814 step 4b.3c: the rotation of a placement
    /// frame). A quarter turn takes `+x` to `-z`, `-z` to `-x`, `-x` to `+z` and `+z` to `+x`;
    /// a negative count turns clockwise.
    pub fn turned(self, quarters: i64) -> Self {
        const RING: [RackFacing; 4] = [
            RackFacing::PlusX,
            RackFacing::MinusZ,
            RackFacing::MinusX,
            RackFacing::PlusZ,
        ];
        let at = RING
            .iter()
            .position(|f| *f == self)
            .expect("a facing is in the ring");
        RING[(at as i64 + quarters).rem_euclid(4) as usize]
    }

    /// The unit `[x, z]` direction.
    fn unit(self) -> [i64; 2] {
        match self {
            Self::PlusX => [1, 0],
            Self::MinusX => [-1, 0],
            Self::PlusZ => [0, 1],
            Self::MinusZ => [0, -1],
        }
    }

    /// The unit `[x, z]` direction a face looks out along, and the viewer's
    /// right-hand direction on that face. A viewer looking at a face from
    /// outside looks along the negative of the outward direction, so right is
    /// `(outward.z, -outward.x)`.
    pub fn face_axes(self, face: DeviceFace) -> ([i64; 2], [i64; 2]) {
        let [x, z] = self.unit();
        let (x, z) = match face {
            DeviceFace::Front => (x, z),
            DeviceFace::Rear => (-x, -z),
        };
        ([x, z], [z, -x])
    }
}

/// Which face of its rack a port sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceFace {
    Front,
    Rear,
}

impl DeviceFace {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Front => "front",
            Self::Rear => "rear",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "front" => Some(Self::Front),
            "rear" => Some(Self::Rear),
            _ => None,
        }
    }
}

/// The authored U frame and facing of one placed rack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RackFaceGeometry {
    pub facing: RackFacing,
    /// Height of one rack unit.
    pub u_pitch_nm: NonZeroU64,
    /// Height of the bottom of U1 above the rack floor.
    pub u_origin_nm: u64,
}

/// The authored offset of one port on one face of its device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortFace {
    pub face: DeviceFace,
    /// Right of the face center, seen from outside.
    pub x_nm: i64,
    /// Above the bottom of the device's rack-U slot.
    pub y_nm: i64,
}

#[cfg(test)]
mod tests {
    use super::RackFacing::{self, *};

    #[test]
    fn a_quarter_turn_is_counter_clockwise_seen_from_above() {
        // +x goes to -z, -z to -x, -x to +z and +z to +x: the same rotation as a position.
        for (from, to) in [
            (PlusX, MinusZ),
            (MinusZ, MinusX),
            (MinusX, PlusZ),
            (PlusZ, PlusX),
        ] {
            assert_eq!(from.turned(1), to);
            assert_eq!(to.turned(-1), from);
        }
        for facing in [PlusX, MinusX, PlusZ, MinusZ] {
            assert_eq!(facing.turned(4), facing);
            assert_eq!(facing.turned(2), RackFacing::turned(facing.turned(1), 1));
            assert_eq!(facing.turned(-3), facing.turned(1));
        }
    }
}
