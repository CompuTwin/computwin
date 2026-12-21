use super::{installation::bound, Model, RankedReach, Table, TermBindings};
use crate::model_store::ModelResolver;
use anyhow::Result;
use fabric_model::face_geometry::RackFaceGeometry;
use fabric_verilog::{
    constraints::{ConstraintProperty, ConstraintValue},
    identity::escape,
    specification::ComponentKind,
};
use std::collections::{BTreeMap, BTreeSet};

/// The named reach slice has live geometry rows only. Prove that it covers
/// the full stored census, then compare the rows to their bound definitions.
pub(super) fn covers(model: &Model, bindings: &TermBindings, reach: &RankedReach) -> Result<bool> {
    if !model.placements.is_empty()
        || !model.variant_contexts.is_empty()
        || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
    {
        return Ok(false);
    }

    let mut resolver = ModelResolver::new(model);
    let geometry = &reach.geometry;
    let mut ports = 0u128;
    let mut racks = 0u128;
    for key in model.rows.keys() {
        let total = match key.table {
            Table::PortFaces => &mut ports,
            Table::RackFaceGeometry => &mut racks,
            _ => continue,
        };
        let Some(count) = model.placement_counts.get(&key.term) else {
            return Ok(false);
        };
        let Some(updated) = total.checked_add(*count) else {
            return Ok(false);
        };
        *total = updated;
    }
    if ports != geometry.port_faces.len() as u128
        || racks != geometry.rack_face_geometry.len() as u128
    {
        return Ok(false);
    }

    let mut faces = BTreeMap::new();
    let devices: BTreeSet<_> = geometry
        .exact_port_inventories()
        .map(|(owner, _)| owner)
        .collect();
    for owner in devices {
        let at = resolver.resolve_instance(owner)?;
        let component = bound(model, bindings, at.term)?;
        for (terminal, face) in component
            .specification
            .port_faces_nm()
            .map_err(anyhow::Error::msg)?
        {
            let port = format!("{owner}/{}", escape(&terminal));
            if faces.insert(port, face).is_some() {
                return Ok(false);
            }
        }
    }
    if faces != geometry.port_faces {
        return Ok(false);
    }

    let frames = crate::verilog_placement::absolute_frames(&reach.constraints)?;
    let mut rack_faces = BTreeMap::new();
    for rack in &geometry.racks {
        let placed = resolver.resolve_instance(&rack.id)?;
        let rack_spec = bound(model, bindings, placed.term)?;
        let Some((u_pitch_nm, u_origin_nm)) = rack_spec
            .specification
            .rack_u_frame_nm()
            .map_err(anyhow::Error::msg)?
        else {
            continue;
        };
        if rack_spec.specification.kind != ComponentKind::Rack {
            return Ok(false);
        }

        let mut typed_row = None;
        for (depth, &(term, _)) in placed.chain.iter().enumerate().rev() {
            if !bindings.terms.contains_key(&term) {
                continue;
            }
            let part = bound(model, bindings, term)?;
            if part.specification.kind == ComponentKind::Row {
                let path =
                    crate::build::constraints::render_chain_in(model, &placed.chain[..depth]);
                typed_row = Some((path, part.specification.rack_facing));
                break;
            }
        }
        let Some((row, Some(facing))) = typed_row else {
            continue;
        };
        if rack.row.as_deref() != Some(row.as_str())
            || reach.constraints.obligations.iter().any(|clause| {
                clause.target == rack.id
                    && clause.property == ConstraintProperty::Row
                    && !matches!(&clause.value, ConstraintValue::CellReferences { cells }
                        if cells.as_slice() == [row.as_str()])
            })
        {
            return Ok(false);
        }

        let (rotation, position) = if let Some(frame) = frames.get(&rack.id) {
            if frame.orientation.is_some()
                || !crate::placement_frame::is_quarter_turn(frame.rotation_udeg)
            {
                return Ok(false);
            }
            let point = crate::verilog_placement::position_of_mm(&frame.position_mm)?;
            (frame.rotation_udeg, point.exact_finite_key())
        } else {
            (0, None)
        };
        if rack.orientation.is_some()
            || rack.rotation_udeg.unwrap_or(0) != rotation
            || rack
                .position_3d
                .as_ref()
                .and_then(|position| position.exact_finite_key())
                != position
            || rack.envelope_mm != crate::verilog_placement::rack_envelope_of(&rack.id, &rack_spec)?
        {
            return Ok(false);
        }
        let facing = facing.turned(crate::placement_frame::quarter_turns(rotation));
        if rack_faces
            .insert(
                rack.id.clone(),
                RackFaceGeometry {
                    facing,
                    u_pitch_nm,
                    u_origin_nm,
                },
            )
            .is_some()
        {
            return Ok(false);
        }
    }
    Ok(rack_faces == geometry.rack_face_geometry)
}
