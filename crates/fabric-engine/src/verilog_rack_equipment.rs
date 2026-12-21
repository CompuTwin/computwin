//! Source-bound passive physical inventory and strict persisted admission.
use anyhow::{Context, Result};
use fabric_model::{RackEquipmentDef, RackEquipmentRole};
use fabric_verilog::specification::{ComponentKind, Unit};

/// The inventory row of one passive part at `path` in the rack at `rack_path`: a pure function of
/// its bound specification, shared by the flat lowering and the per-term rows.
pub(crate) fn equipment_def(
    path: &str,
    rack_path: impl FnOnce() -> Result<String>,
    bound: &fabric_verilog::specification::BoundSpecification,
) -> Result<RackEquipmentDef> {
    // A module tray (RT-ARCH-814 step 4b.3g) is rack inventory with a height and a module
    // count; its hierarchy node stays a tray.
    let tray = crate::verilog_panels::is_module_tray(bound);
    let role = if tray {
        RackEquipmentRole::ModuleTray
    } else {
        bound
            .specification
            .rack_equipment
            .as_ref()
            .context("passive equipment role missing")?
            .role
    };
    let module_positions = if tray {
        Some(
            bound
                .facts
                .get("module_positions")
                .and_then(|q| q.value)
                .filter(|&v| v > 0)
                .context("a module tray requires known positive module_positions")?
                .try_into()?,
        )
    } else {
        None
    };
    let height = bound
        .facts
        .get("rack_units")
        .filter(|q| q.unit == Unit::RackUnits)
        .and_then(|q| q.value)
        .filter(|&v| v > 0)
        .context("passive equipment requires known positive rack_units")?;
    Ok(RackEquipmentDef {
        path: path.to_owned(),
        rack_path: rack_path()?,
        role,
        height_u: height.try_into()?,
        part: crate::verilog::authored_device_part(&bound.specification),
        module_positions,
    })
}

/// Whether a bound specification is passive rack inventory: rack equipment or a module tray.
pub(crate) fn is_equipment(bound: &fabric_verilog::specification::BoundSpecification) -> bool {
    bound.specification.kind == ComponentKind::RackEquipment
        || crate::verilog_panels::is_module_tray(bound)
}
