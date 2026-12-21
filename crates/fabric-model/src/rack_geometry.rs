//! RT-ARCH-091: one authority for rack physical geometry.
//!
//! A rack's U pitch and usable width come from exactly one of:
//!
//! - authored dimensions (`physical_templates.racks[*].slot_pitch_m` and
//!   `width_m`);
//! - under an explicit diagnostic policy only, [`DIAGNOSTIC_DEFAULT_V1`],
//!   which is labelled as diagnostic rather than authored evidence.
//!
//! A versioned rack-geometry catalog reference is not yet part of the
//! persisted structure format; adding one is an explicit format version
//! decision recorded on RT-ARCH-091.
//!
//! [`DIAGNOSTIC_DEFAULT_V1`] is the only place a standard-rack number may
//! appear in production code. Every layer resolves geometry through
//! [`resolve_rack_geometry`] and never re-defaults on its own.

use serde::{Deserialize, Serialize};

use crate::schema::RackPhysicalSpec;

/// Rack U pitch and usable width, in meters.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RackGeometry {
    pub slot_pitch_m: f64,
    pub width_m: f64,
}

/// Versioned identity of the diagnostic default geometry.
pub const DIAGNOSTIC_DEFAULT_V1_ID: &str = "computwin.rack-geometry.diagnostic-default/v1";

/// The single versioned diagnostic default: a 44 mm U pitch and 600 mm
/// cabinet width. It is never authored evidence; checked mode rejects it.
pub const DIAGNOSTIC_DEFAULT_V1: RackGeometry = RackGeometry {
    slot_pitch_m: 0.044,
    width_m: 0.6,
};

/// How a caller treats absent geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RackGeometryPolicy {
    /// Physical feasibility is claimed: geometry must be authored.
    Checked,
    /// Diagnostic review: absent geometry resolves to
    /// [`DIAGNOSTIC_DEFAULT_V1`], labelled `diagnostic_only`.
    Diagnostic,
}

/// Where a resolved geometry came from. In-memory provenance only: it is
/// never serialized or decoded (RT-ARCH-764).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RackGeometrySource {
    Authored,
    DiagnosticOnly { policy: String },
}

/// Geometry plus its provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedRackGeometry {
    pub geometry: RackGeometry,
    pub source: RackGeometrySource,
}

impl ResolvedRackGeometry {
    /// Whether this geometry may support checked physical evidence.
    pub fn is_evidence(&self) -> bool {
        !matches!(self.source, RackGeometrySource::DiagnosticOnly { .. })
    }
}

/// Rack geometry resolution failures.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RackGeometryError {
    #[error(
        "rack '{rack}' has no authored geometry; checked physical refinement never \
         substitutes a default"
    )]
    Absent { rack: String },
    #[error("rack '{rack}' authors only one of slot_pitch_m and width_m; {field} is missing")]
    Incomplete { rack: String, field: &'static str },
    #[error("rack '{rack}' {field} must be finite and positive, got {value}")]
    NonPositive {
        rack: String,
        field: &'static str,
        value: f64,
    },
}

fn positive(rack: &str, field: &'static str, value: f64) -> Result<f64, RackGeometryError> {
    if value.is_finite() && value > 0.0 {
        Ok(value)
    } else {
        Err(RackGeometryError::NonPositive {
            rack: rack.to_string(),
            field,
            value,
        })
    }
}

/// Resolve one rack's geometry from its authored physical spec (if any) and
/// the caller's policy.
pub fn resolve_rack_geometry(
    rack: &str,
    spec: Option<&RackPhysicalSpec>,
    policy: RackGeometryPolicy,
) -> Result<ResolvedRackGeometry, RackGeometryError> {
    let authored_pitch = spec
        .and_then(|spec| spec.slot_pitch_m)
        .map(|value| positive(rack, "slot_pitch_m", value))
        .transpose()?;
    let authored_width = spec
        .and_then(|spec| spec.width_m)
        .map(|value| positive(rack, "width_m", value))
        .transpose()?;

    match (authored_pitch, authored_width) {
        (Some(slot_pitch_m), Some(width_m)) => Ok(ResolvedRackGeometry {
            geometry: RackGeometry {
                slot_pitch_m,
                width_m,
            },
            source: RackGeometrySource::Authored,
        }),
        (None, None) if policy == RackGeometryPolicy::Diagnostic => Ok(ResolvedRackGeometry {
            geometry: DIAGNOSTIC_DEFAULT_V1,
            source: RackGeometrySource::DiagnosticOnly {
                policy: DIAGNOSTIC_DEFAULT_V1_ID.to_string(),
            },
        }),
        (None, None) => Err(RackGeometryError::Absent {
            rack: rack.to_string(),
        }),
        (Some(_), None) => Err(RackGeometryError::Incomplete {
            rack: rack.to_string(),
            field: "width_m",
        }),
        (None, Some(_)) => Err(RackGeometryError::Incomplete {
            rack: rack.to_string(),
            field: "slot_pitch_m",
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(slot_pitch_m: Option<f64>, width_m: Option<f64>) -> RackPhysicalSpec {
        RackPhysicalSpec {
            slot_pitch_m,
            width_m,
        }
    }

    #[test]
    fn authored_geometry_is_evidence_and_defaults_are_diagnostic_only() {
        let authored = resolve_rack_geometry(
            "r",
            Some(&spec(Some(0.05), Some(0.7))),
            RackGeometryPolicy::Checked,
        )
        .unwrap();
        assert_eq!(authored.geometry.slot_pitch_m, 0.05);
        assert_eq!(authored.geometry.width_m, 0.7);
        assert!(authored.is_evidence());

        assert_eq!(
            resolve_rack_geometry("r", None, RackGeometryPolicy::Checked),
            Err(RackGeometryError::Absent { rack: "r".into() })
        );
        let diagnostic = resolve_rack_geometry("r", None, RackGeometryPolicy::Diagnostic).unwrap();
        assert_eq!(diagnostic.geometry, DIAGNOSTIC_DEFAULT_V1);
        assert!(!diagnostic.is_evidence());
        assert_eq!(
            diagnostic.source,
            RackGeometrySource::DiagnosticOnly {
                policy: DIAGNOSTIC_DEFAULT_V1_ID.into()
            }
        );
    }

    #[test]
    fn partial_or_non_positive_geometry_is_rejected_in_every_policy() {
        for policy in [RackGeometryPolicy::Checked, RackGeometryPolicy::Diagnostic] {
            assert!(matches!(
                resolve_rack_geometry("r", Some(&spec(Some(0.05), None)), policy),
                Err(RackGeometryError::Incomplete {
                    field: "width_m",
                    ..
                })
            ));
            assert!(matches!(
                resolve_rack_geometry("r", Some(&spec(None, Some(0.6))), policy),
                Err(RackGeometryError::Incomplete {
                    field: "slot_pitch_m",
                    ..
                })
            ));
            assert!(matches!(
                resolve_rack_geometry("r", Some(&spec(Some(0.0), Some(0.6))), policy),
                Err(RackGeometryError::NonPositive { .. })
            ));
            assert!(matches!(
                resolve_rack_geometry("r", Some(&spec(Some(0.05), Some(f64::NAN))), policy),
                Err(RackGeometryError::NonPositive { .. })
            ));
        }
    }
}
