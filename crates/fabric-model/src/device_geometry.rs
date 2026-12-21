//! Engine-owned device envelopes and physical port grids.
//!
//! Catalog rows/columns describe physical cages, not logical breakout endpoints.
//! Dimensions without a manufacturer drawing are modeled envelopes in meters.

use serde::{Deserialize, Serialize};

use crate::PositionDef;

#[derive(Debug, Clone, Copy)]
pub struct CatalogPortLayout {
    pub name: &'static str,
    pub rows: u32,
    pub columns: u32,
    pub image: Option<(&'static str, &'static str)>,
}

/// The faceplate-layout catalog format; any other token is rejected.
pub const FACEPLATE_LAYOUT_FORMAT: &str = "computwin.faceplate-layouts/v1";

const BUILTIN_FACEPLATE_LAYOUTS: &str = include_str!("faceplate_layouts.v1.json");

/// Versioned catalog of typed physical faceplate layouts.
///
/// This is the single product-to-layout owner. Consumers select a record by
/// byte-exact product identity and exact physical cage count; they never
/// match product names or synthesize a grid from a port count.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceplateLayoutCatalog {
    pub format: String,
    #[serde(default)]
    pub description: Option<String>,
    pub layouts: Vec<FaceplateLayoutRecord>,
}

/// One product's physical cage arrangement.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceplateLayoutRecord {
    pub product_id: String,
    /// Physical transceiver cages, not logical breakout ports.
    pub cage_count: u32,
    pub layout: String,
    pub rows: u32,
    pub columns: u32,
    pub numbering: String,
    /// `[row, column]` for each physical cage, ordered by cage index.
    pub cages: Vec<[u32; 2]>,
    #[serde(default)]
    pub image: Option<FaceplateImage>,
    pub provenance: FaceplateProvenance,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceplateImage {
    pub url: String,
    pub alt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceplateProvenance {
    pub source: String,
    pub review_state: FaceplateReviewState,
}

/// Review state of a layout record. `PendingHumanReview` is never
/// vendor-certified evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaceplateReviewState {
    PendingHumanReview,
    Reviewed,
}

impl FaceplateReviewState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PendingHumanReview => "pending_human_review",
            Self::Reviewed => "reviewed",
        }
    }
}

impl FaceplateLayoutCatalog {
    /// Parse and validate a catalog document; malformed records fail closed.
    pub fn parse(json: &str) -> Result<Self, String> {
        let catalog: Self =
            serde_json::from_str(json).map_err(|error| format!("faceplate catalog: {error}"))?;
        catalog.validate()?;
        Ok(catalog)
    }

    pub fn validate(&self) -> Result<(), String> {
        crate::format_id::admit_format("faceplate catalog", &self.format, FACEPLATE_LAYOUT_FORMAT)?;
        let mut identities = std::collections::BTreeSet::new();
        for record in &self.layouts {
            let id = &record.product_id;
            if id.is_empty() || id.trim() != id {
                return Err(format!("faceplate product identity '{id}' is not exact"));
            }
            if !identities.insert(id.as_str()) {
                return Err(format!("faceplate product identity '{id}' is ambiguous"));
            }
            if record.cage_count == 0 || record.rows == 0 || record.columns == 0 {
                return Err(format!("faceplate '{id}' has an empty cage grid"));
            }
            if record.layout.is_empty() || record.numbering.is_empty() {
                return Err(format!("faceplate '{id}' has no layout or numbering name"));
            }
            if record.cages.len() != record.cage_count as usize {
                return Err(format!(
                    "faceplate '{id}' lists {} cage coordinates for {} cages",
                    record.cages.len(),
                    record.cage_count
                ));
            }
            let mut seen = std::collections::BTreeSet::new();
            for (index, [row, column]) in record.cages.iter().copied().enumerate() {
                if row >= record.rows || column >= record.columns {
                    return Err(format!(
                        "faceplate '{id}' cage {index} at [{row}, {column}] is outside {}x{}",
                        record.rows, record.columns
                    ));
                }
                if !seen.insert((row, column)) {
                    return Err(format!(
                        "faceplate '{id}' cage {index} duplicates coordinate [{row}, {column}]"
                    ));
                }
            }
            if record.provenance.source.trim().is_empty() {
                return Err(format!("faceplate '{id}' has no provenance source"));
            }
        }
        Ok(())
    }

    /// Exact product identity and exact physical cage count, or nothing.
    pub fn lookup(&self, product_id: &str, cages: u32) -> Option<&FaceplateLayoutRecord> {
        self.layouts
            .iter()
            .find(|record| record.product_id == product_id && record.cage_count == cages)
    }
}

/// The built-in, validated faceplate catalog.
pub fn faceplate_layout_catalog() -> &'static FaceplateLayoutCatalog {
    static CATALOG: std::sync::OnceLock<FaceplateLayoutCatalog> = std::sync::OnceLock::new();
    CATALOG.get_or_init(|| {
        FaceplateLayoutCatalog::parse(BUILTIN_FACEPLATE_LAYOUTS)
            .expect("built-in faceplate catalog is validated by its unit tests")
    })
}

/// Typed faceplate layout for an exact product identity and cage count.
pub fn faceplate_layout(product_id: &str, cages: u32) -> Option<&'static FaceplateLayoutRecord> {
    faceplate_layout_catalog().lookup(product_id, cages)
}

/// Exact identities shared by switch detail and connector placement.
pub fn catalog_port_layout(part: &str, cages: u32) -> Option<CatalogPortLayout> {
    let record = faceplate_layout(part, cages)?;
    Some(CatalogPortLayout {
        name: record.layout.as_str(),
        rows: record.rows,
        columns: record.columns,
        image: record
            .image
            .as_ref()
            .map(|image| (image.url.as_str(), image.alt.as_str())),
    })
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct GeometryBox {
    pub center: PositionDef,
    pub size: PositionDef,
}

/// Compact resolved dimensions retained with the engine model. All coordinates
/// are relative to the authored bottom-center device origin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceGeometry {
    pub width_m: f64,
    pub height_m: f64,
    pub depth_m: f64,
    pub connector_z_offset_m: f64,
    pub port_span_m: f64,
    pub port_count: u32,
    pub port_rows: u32,
    pub port_columns: u32,
    pub port_row_pitch_m: f64,
    pub port_top_m: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_layout: Option<String>,
}

impl DeviceGeometry {
    pub fn resolve(
        part: Option<&str>,
        count: u32,
        rack_width: f64,
        slot_pitch: f64,
        height_u: u32,
        connector_z_offset_m: f64,
    ) -> Self {
        let catalog = part.and_then(|part| catalog_port_layout(part, count));
        let height_m = height_u as f64 * slot_pitch;
        let (rows, columns, top) = catalog.map_or((1, count, slot_pitch), |layout| {
            (layout.rows, layout.columns, height_m)
        });
        Self {
            width_m: rack_width * (0.4826 / crate::rack_geometry::DIAGNOSTIC_DEFAULT_V1.width_m),
            height_m,
            depth_m: 0.75,
            connector_z_offset_m,
            port_span_m: rack_width * 0.8,
            port_count: count,
            port_rows: rows,
            port_columns: columns,
            port_row_pitch_m: top / rows as f64,
            port_top_m: top,
            catalog_layout: catalog.map(|layout| layout.name.to_owned()),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if [
            self.width_m,
            self.height_m,
            self.depth_m,
            self.port_span_m,
            self.port_row_pitch_m,
            self.port_top_m,
        ]
        .iter()
        .any(|v| !v.is_finite() || *v <= 0.0)
            || !self.connector_z_offset_m.is_finite()
            || self.port_rows == 0
            || self.port_rows.checked_mul(self.port_columns) != Some(self.port_count)
            || self.port_span_m > self.width_m
            || self.port_top_m > self.height_m + 1e-9
            || (self.port_row_pitch_m * self.port_rows as f64 - self.port_top_m).abs() > 1e-9
        {
            return Err("invalid resolved device envelope or physical port grid".into());
        }
        Ok(())
    }

    pub fn bounds(&self, origin: PositionDef) -> GeometryBox {
        GeometryBox {
            center: PositionDef {
                x: origin.x,
                y: origin.y + self.height_m / 2.0,
                z: origin.z + self.connector_z_offset_m - self.depth_m / 2.0,
            },
            size: PositionDef {
                x: self.width_m,
                y: self.height_m,
                z: self.depth_m,
            },
        }
    }

    pub fn port_offset(&self, index: u32, count: u32) -> Option<PositionDef> {
        if count == 0 || index >= count {
            return None;
        }
        let (rows, columns, top, pitch) = if count == self.port_count {
            (
                self.port_rows,
                self.port_columns,
                self.port_top_m,
                self.port_row_pitch_m,
            )
        } else {
            // Separate banks (for example compute NVLink) retain their own
            // declared count; they must not borrow a catalog primary-bank grid.
            (1, count, self.port_row_pitch_m, self.port_row_pitch_m)
        };
        Some(PositionDef {
            x: -self.port_span_m / 2.0
                + (index / rows) as f64 * self.port_span_m / columns as f64
                + self.port_span_m / columns as f64 / 2.0,
            y: top - (index % rows) as f64 * pitch - pitch / 2.0,
            z: self.connector_z_offset_m,
        })
    }

    pub fn cage_span(&self, count: u32) -> f64 {
        let columns = if count == self.port_count {
            self.port_columns
        } else {
            count
        };
        if columns == 0 {
            return 0.0;
        }
        (self.port_span_m / columns as f64).min(self.port_span_m * 0.1)
    }

    pub fn connector_offset(
        &self,
        port: u32,
        count: u32,
        face: u32,
        faces: u32,
    ) -> Option<PositionDef> {
        if faces == 0 || face >= faces {
            return None;
        }
        let mut position = self.port_offset(port, count)?;
        if faces > 1 {
            let span = self.cage_span(count);
            position.x += -span / 2.0 + (face as f64 + 0.5) * span / faces as f64;
        }
        Some(position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn builtin_value() -> serde_json::Value {
        serde_json::from_str(BUILTIN_FACEPLATE_LAYOUTS).unwrap()
    }

    fn reject(value: serde_json::Value, needle: &str) {
        let error = FaceplateLayoutCatalog::parse(&value.to_string())
            .expect_err("malformed faceplate metadata must fail closed");
        assert!(error.contains(needle), "{needle}: {error}");
    }

    #[test]
    fn builtin_faceplate_catalog_freezes_the_migrated_layouts() {
        let catalog = faceplate_layout_catalog();
        assert_eq!(catalog.format, FACEPLATE_LAYOUT_FORMAT);
        for (product, layout, rows, columns) in [
            ("ARIA-SW-800G-64-TH5-ACF", "aria_800g_4x16", 4, 16),
            ("920-9N42F-00RI-7C0", "osfp_2x32", 2, 32),
        ] {
            let record = faceplate_layout(product, 64).expect("migrated layout");
            assert_eq!(
                (record.layout.as_str(), record.rows, record.columns),
                (layout, rows, columns)
            );
            assert_eq!(record.numbering, "column_major_top_bottom");
            assert_eq!(
                record.provenance.review_state,
                FaceplateReviewState::PendingHumanReview
            );
            // Byte-identical with the pre-migration column-major formula.
            for (index, cage) in record.cages.iter().enumerate() {
                let index = index as u32;
                assert_eq!(*cage, [index % rows, index / rows]);
            }
            // Logical breakout ports are not cages.
            assert!(faceplate_layout(product, 128).is_none());
        }
        let aria = catalog_port_layout("ARIA-SW-800G-64-TH5-ACF", 64).unwrap();
        assert_eq!(
            aria.image,
            Some((
                "/assets/hardware/aria-switch-800g.webp",
                "Aria Switch 800G front panel"
            ))
        );
        assert!(catalog_port_layout("920-9N42F-00RI-7C0", 64)
            .unwrap()
            .image
            .is_none());
    }

    #[test]
    fn the_faceplate_catalog_format_is_v1_and_any_other_is_rejected() {
        assert_eq!(FACEPLATE_LAYOUT_FORMAT, "computwin.faceplate-layouts/v1");
        let catalog =
            FaceplateLayoutCatalog::parse(BUILTIN_FACEPLATE_LAYOUTS).expect("v1 faceplate catalog");
        assert_eq!(catalog.format, FACEPLATE_LAYOUT_FORMAT);
        for other in [
            "computwin.faceplate-layouts/v2",
            "computwin.faceplate-layouts/v0",
            "racktwin.faceplate-layouts/v1",
            "",
        ] {
            let mut value = builtin_value();
            assert_eq!(value["format"], FACEPLATE_LAYOUT_FORMAT);
            value["format"] = other.into();
            let error = FaceplateLayoutCatalog::parse(&value.to_string()).unwrap_err();
            assert_eq!(
                error,
                format!(
                    "unsupported faceplate catalog format: found {other}, accepted \
                     computwin.faceplate-layouts/v1"
                )
            );
        }
    }

    #[test]
    fn malformed_faceplate_metadata_fails_closed() {
        let mut value = builtin_value();
        value["layouts"][1]["product_id"] = "ARIA-SW-800G-64-TH5-ACF".into();
        reject(value, "ambiguous");

        let mut value = builtin_value();
        value["layouts"][0]["product_id"] = " ARIA-SW-800G-64-TH5-ACF".into();
        reject(value, "not exact");

        let mut value = builtin_value();
        value["layouts"][0]["cage_count"] = 63.into();
        reject(value, "cage coordinates");

        let mut value = builtin_value();
        value["layouts"][0]["cages"].as_array_mut().unwrap().pop();
        reject(value, "cage coordinates");

        let mut value = builtin_value();
        value["layouts"][0]["cages"][1] = serde_json::json!([0, 0]);
        reject(value, "duplicates");

        let mut value = builtin_value();
        value["layouts"][0]["cages"][5] = serde_json::json!([4, 0]);
        reject(value, "outside");

        let mut value = builtin_value();
        value["layouts"][0]["provenance"]["review_state"] = "vendor_certified".into();
        reject(value, "faceplate catalog");

        let mut value = builtin_value();
        value["layouts"][0]["inferred_from_ports"] = true.into();
        reject(value, "faceplate catalog");

        // Removing a product's record removes its layout; nothing reconstructs it.
        let mut value = builtin_value();
        value["layouts"].as_array_mut().unwrap().remove(0);
        let catalog = FaceplateLayoutCatalog::parse(&value.to_string()).unwrap();
        assert!(catalog.lookup("ARIA-SW-800G-64-TH5-ACF", 64).is_none());
        assert!(catalog.lookup("920-9N42F-00RI-7C0", 64).is_some());
    }

    #[test]
    fn exact_catalog_grid_and_custom_dimensions_are_validated() {
        let g = DeviceGeometry::resolve(Some("ARIA-SW-800G-64-TH5-ACF"), 64, 0.8, 0.05, 2, 0.5);
        g.validate().unwrap();
        assert_eq!((g.port_rows, g.port_columns), (4, 16));
        assert_eq!(g.connector_offset(63, 64, 1, 2).unwrap().z, 0.5);
        assert!(g.connector_offset(64, 64, 0, 2).is_none());
        assert!(g.connector_offset(0, 64, 2, 2).is_none());
        assert!(catalog_port_layout("aria-sw-800g-64-th5-acf", 64).is_none());
        assert!(catalog_port_layout("ARIA-SW-800G-64-TH5-ACF", 128).is_none());
        let mut bad = g.clone();
        bad.port_columns = 15;
        assert!(bad.validate().is_err());
        bad = g.clone();
        bad.connector_z_offset_m = f64::NAN;
        assert!(bad.validate().is_err());
        bad = g;
        bad.port_top_m = 0.3;
        assert!(bad.validate().is_err());
    }
}
