//! Reconstruct normalized binary continuity exclusively from bound fixed parts.
use anyhow::Result;
use fabric_model::{binary_cable_map::BinaryCablePositionMap, connector_id::ConnectorId};
use fabric_verilog::{identity::escape, specification::ComponentSpecification};

pub(crate) fn from_specification(
    path: &str,
    spec: &ComponentSpecification,
) -> Result<Option<BinaryCablePositionMap>> {
    let Some(map) = spec.cable.as_ref().and_then(|c| c.position_map.as_ref()) else {
        return Ok(None);
    };
    spec.validate()?;
    let a = ConnectorId::Opaque(format!("{path}/{}", escape(&spec.lane_groups[0].id)).into());
    let b = ConnectorId::Opaque(format!("{path}/{}", escape(&spec.lane_groups[1].id)).into());
    let mut strands = map.strands.clone();
    for strand in &mut strands {
        strand.a.terminal = a.to_string();
        strand.b.terminal = b.to_string();
    }
    strands.sort_by_key(|s| s.a.position);
    let normalized = BinaryCablePositionMap {
        schema_version: 1,
        specification_id: spec.id.clone(),
        specification_revision: spec.revision.clone(),
        connector_a: a,
        connector_b: b,
        strands,
    };
    normalized.validate_shape().map_err(anyhow::Error::msg)?;
    Ok(Some(normalized))
}
