//! Resolved panel dimensions shared by connector placement and viewers.

use serde::{Deserialize, Serialize};

use crate::PositionDef;

/// Physical envelope and connector grid, in meters relative to the panel origin.
/// Row density is optional: old height-only templates retain a single row.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PanelGeometry {
    pub width_m: f64,
    pub height_m: f64,
    pub depth_m: f64,
    pub center_z_offset_m: f64,
    pub port_span_m: f64,
    pub row_pitch_m: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub positions_per_row: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry() -> PanelGeometry {
        PanelGeometry {
            width_m: 0.4826,
            height_m: 0.132,
            depth_m: 0.15,
            center_z_offset_m: 0.375,
            port_span_m: 0.48,
            row_pitch_m: 0.044,
            positions_per_row: Some(128),
        }
    }

    #[test]
    fn three_u_panel_keeps_128_128_32_positions_in_distinct_rows() {
        let geometry = geometry();
        geometry.validate(288, 288).unwrap();
        let mut counts = [0; 3];
        for index in 0..288 {
            let front = geometry.connector_offset(index, 288, true).unwrap();
            let back = geometry.connector_offset(index, 288, false).unwrap();
            let row = index / 128;
            counts[row as usize] += 1;
            assert!((front.y - (row as f64 + 0.5) * 0.044).abs() < 1e-9);
            assert!(front.y > 0.0 && front.y < geometry.height_m);
            assert_eq!(front.x, back.x);
            assert_eq!(front.y, back.y);
            assert!((front.z - 0.3).abs() < 1e-9 && (back.z - 0.45).abs() < 1e-9);
        }
        assert_eq!(counts, [128, 128, 32]);
        assert_eq!(
            geometry.connector_offset(0, 288, true).unwrap().x,
            geometry.connector_offset(256, 288, true).unwrap().x
        );
        assert!(geometry.connector_offset(288, 288, true).is_none());
    }

    #[test]
    fn panel_rows_must_fit_finite_enclosure_and_legacy_single_rows_still_work() {
        let mut geometry = geometry();
        geometry.height_m = 0.044;
        assert!(geometry.validate(288, 288).is_err());
        geometry.positions_per_row = None;
        geometry.validate(288, 288).unwrap();
        assert_eq!(geometry.connector_offset(287, 288, false).unwrap().y, 0.022);
        geometry.depth_m = f64::NAN;
        assert!(geometry.validate(288, 288).is_err());
    }
}

impl PanelGeometry {
    pub fn validate(&self, front: u32, back: u32) -> Result<(), String> {
        if [
            self.width_m,
            self.height_m,
            self.depth_m,
            self.port_span_m,
            self.row_pitch_m,
        ]
        .iter()
        .any(|value| !value.is_finite() || *value <= 0.0)
            || !self.center_z_offset_m.is_finite()
            || self.port_span_m > self.width_m
            || self.positions_per_row == Some(0)
        {
            return Err(
                "panel geometry requires positive finite dimensions and row capacity".into(),
            );
        }
        if let Some(columns) = self.positions_per_row {
            let rows = front.max(back).div_ceil(columns);
            if rows as f64 * self.row_pitch_m > self.height_m + 1e-9 {
                return Err("configured connector rows exceed the panel height".into());
            }
        }
        Ok(())
    }

    /// Preserve row/column numbering on a partially populated final row.
    pub fn connector_offset(&self, index: u32, count: u32, front: bool) -> Option<PositionDef> {
        if index >= count {
            return None;
        }
        let columns = self.positions_per_row.unwrap_or(count).min(count);
        if columns == 0 {
            return None;
        }
        let row = index / columns;
        let column = index % columns;
        Some(PositionDef {
            x: -self.port_span_m / 2.0 + (column as f64 + 0.5) * self.port_span_m / columns as f64,
            y: (row as f64 + 0.5) * self.row_pitch_m,
            z: self.center_z_offset_m
                + if front {
                    -self.depth_m / 2.0
                } else {
                    self.depth_m / 2.0
                },
        })
    }
}

/// Authored connector row density and height without an assumed enclosure or XYZ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelRowLayout {
    pub positions_per_row: u32,
    pub row_height_u: u32,
}

impl PanelRowLayout {
    /// Minimum rack height implied by the authored number of connector rows.
    pub fn required_height_u(&self, front: u32, back: u32) -> Result<u32, String> {
        if self.positions_per_row == 0 || self.row_height_u == 0 || front.max(back) == 0 {
            return Err(
                "panel row layout requires positive capacity, row height and positions".into(),
            );
        }
        front
            .max(back)
            .div_ceil(self.positions_per_row)
            .checked_mul(self.row_height_u)
            .ok_or_else(|| "panel row layout height overflows rack units".into())
    }

    /// Check positive facts and fit when the enclosure height is known.
    pub fn validate(&self, front: u32, back: u32, height_u: Option<u32>) -> Result<(), String> {
        let required = self.required_height_u(front, back)?;
        if height_u.is_some_and(|height| height < required) {
            return Err("configured connector rows exceed the panel height".into());
        }
        Ok(())
    }
}
