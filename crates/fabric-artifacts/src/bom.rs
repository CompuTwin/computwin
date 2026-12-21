//! RT-ARCH-757: one typed enumeration of purchasable items, shared by
//! `bom.csv`, `costed_bom.csv` and `validated_materialized_bom.csv`.
//!
//! [`bom_instances`] lists every purchasable component of a validated view:
//! devices, racks, rack equipment, patch-panel chassis, panel modules and
//! accessories, binary cables (except members of purchased membership
//! assemblies), cable assemblies (except unpurchased membership groupings,
//! whose members are billed as cables) and transceivers. It fails closed unless the
//! bound instances account for every engine BOM row exactly. [`bom_lines`]
//! groups instances on exactly the identity a row prints, so two rows never
//! look alike and two different items never share a row.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result};
use fabric_model::schema::NodeKind;
use fabric_model::{CableMedium, MaterializedView, PartSpec, RackEquipmentRole};

use crate::ArtifactFacts;

/// Columns of `bom.csv` (`computwin.bom.v1`), in order.
pub(crate) const BOM_COLUMNS: [&str; 20] = [
    "category",
    "description",
    "specification",
    "part_status",
    "manufacturer",
    "part_number",
    "model",
    "vendor",
    "sku",
    "uom",
    "role",
    "connector_a",
    "connector_b",
    "medium",
    "strands",
    "length_m",
    "form_factor",
    "capacity_gbps",
    "height_u",
    "quantity",
];

/// One BOM line: a printed procurement identity and its quantity.
///
/// Every field except `quantity` is printed, and lines are grouped on exactly
/// the printed fields. `part` carries `qty = 1`; part quantities are summed
/// into `quantity`. Unprinted part metadata (description, tags, unit price and
/// currency) agrees across every component of the line.
#[derive(Debug, Clone)]
pub struct BomLine {
    /// `switch`, `gpu`, `nvswitch`, `compute`, `rack`, `rack_equipment`,
    /// `patch_panel_chassis`, `patch_panel_module`, `patch_panel_accessory`,
    /// `cable`, `cable_assembly` or `transceiver`.
    pub category: String,
    /// Device hardware specification id, rack type, panel type or
    /// transceiver catalog reference; absent when the view carries none.
    pub specification: Option<String>,
    /// Bound part, or `None` when the component has no part (unbound).
    pub part: Option<PartSpec>,
    /// Device tier for switch-like devices; role for rack equipment.
    pub role: Option<String>,
    /// Connector profile: `<count>x<type>` runs joined by `+`.
    pub connector_a: Option<String>,
    pub connector_b: Option<String>,
    pub medium: Option<CableMedium>,
    pub strands: Option<u32>,
    /// Exact length in metres.
    pub length_m: Option<f64>,
    pub form_factor: Option<String>,
    /// Exact installed transceiver capacity in bit/s; printed in the
    /// `capacity_gbps` column as exact decimal Gbit/s (RT-ARCH-766).
    pub capacity_bps: Option<u64>,
    pub height_u: Option<u32>,
    /// The device specification's source title (its display name), when the
    /// view carries one. Not printed as an identity column: it follows from
    /// the specification and only feeds the description (XIAO w2).
    pub title: Option<String>,
    /// Units: summed part quantities, or one per unbound component.
    pub quantity: u64,
}

/// One purchasable component. `item.part` keeps its authored quantity and
/// `item.quantity` is the number of units this component contributes.
#[derive(Debug, Clone)]
pub(crate) struct BomInstance {
    pub component: String,
    pub item: BomLine,
}

impl BomInstance {
    pub(crate) fn new(component: &str, item: BomLine) -> Result<Self> {
        let mut item = item;
        item.quantity = match &item.part {
            Some(part) => {
                anyhow::ensure!(
                    part.qty > 0,
                    "BOM component '{component}' has a non-positive part quantity"
                );
                u64::from(part.qty)
            }
            None => 1,
        };
        Ok(Self {
            component: component.to_owned(),
            item,
        })
    }
}

fn line(category: &str) -> BomLine {
    BomLine {
        category: category.to_owned(),
        specification: None,
        part: None,
        role: None,
        connector_a: None,
        connector_b: None,
        medium: None,
        strands: None,
        length_m: None,
        form_factor: None,
        capacity_bps: None,
        height_u: None,
        title: None,
        quantity: 0,
    }
}

/// Run-length connector profile, `<count>x<type>` runs joined by `+`.
pub fn connector_profile<'a>(types: impl IntoIterator<Item = &'a str>) -> String {
    let mut runs: Vec<(&str, u64)> = Vec::new();
    for connector in types {
        match runs.last_mut() {
            Some((last, count)) if *last == connector => *count += 1,
            _ => runs.push((connector, 1)),
        }
    }
    runs.iter()
        .map(|(connector, count)| format!("{count}x{connector}"))
        .collect::<Vec<_>>()
        .join("+")
}

fn device_category(kind: &NodeKind) -> Option<&'static str> {
    match kind {
        NodeKind::Switch => Some("switch"),
        NodeKind::Gpu => Some("gpu"),
        NodeKind::NvSwitch => Some("nvswitch"),
        NodeKind::Compute => Some("compute"),
        _ => None,
    }
}

/// The printed `role` of rack equipment. An explicit exhaustive map, so a new
/// role cannot reach `bom.csv` as an empty cell (RT-ARCH-757 review).
fn rack_equipment_role(role: RackEquipmentRole) -> &'static str {
    match role {
        RackEquipmentRole::Cooling => "cooling",
        RackEquipmentRole::Power => "power",
        RackEquipmentRole::ModuleTray => "module_tray",
    }
}

fn exact_part_json(part: &PartSpec) -> Result<String> {
    serde_json::to_string(part)
        .context("artifact egress could not canonicalize exact part identity")
}

/// Enumerate every purchasable component of the view.
pub(crate) fn bom_instances(
    view: &MaterializedView,
    facts: &ArtifactFacts<'_>,
) -> Result<Vec<BomInstance>> {
    crate::work_observation::bom_rows_built();
    enumerate_instances(view, Some(facts))
}

fn enumerate_instances(
    view: &MaterializedView,
    facts: Option<&ArtifactFacts<'_>>,
) -> Result<Vec<BomInstance>> {
    let mut instances = Vec::new();

    for device in &view.devices {
        let category = device_category(&device.node_kind).ok_or_else(|| {
            anyhow::anyhow!(
                "BOM has no category for device '{}' of kind {:?}",
                device.path,
                device.node_kind
            )
        })?;
        let mut item = line(category);
        item.specification = device
            .hardware_facts
            .as_ref()
            .map(|facts| facts.specification_id.clone());
        item.title = device
            .hardware_facts
            .as_ref()
            .and_then(|facts| facts.source.as_ref())
            .map(|source| source.title.trim().to_owned())
            .filter(|title| !title.is_empty());
        if category != "compute" {
            item.role = device.tier.clone();
        }
        item.part = device.part.clone();
        instances.push(BomInstance::new(&device.path, item)?);
    }

    // Engine BOM rows that carry the part of a component the view does not
    // otherwise bind (racks and panel chassis), keyed by (category, component).
    let mut indexed_parts = BTreeMap::<(&str, &str), &PartSpec>::new();
    for item in &view.bom {
        if matches!(item.category.as_str(), "rack" | "patch_panel_chassis")
            && indexed_parts
                .insert(
                    (item.category.as_str(), item.component.as_str()),
                    &item.part,
                )
                .is_some()
        {
            anyhow::bail!(
                "artifact egress found duplicate materialized BOM identity '{}:{}'",
                item.category,
                item.component
            );
        }
    }

    for rack in &view.racks {
        let mut item = line("rack");
        item.specification = Some(rack.rack_type.clone());
        item.part = indexed_parts
            .get(&("rack", rack.id.as_str()))
            .copied()
            .cloned();
        instances.push(BomInstance::new(&rack.id, item)?);
    }

    for equipment in &view.rack_equipment {
        let mut item = line("rack_equipment");
        item.role = Some(rack_equipment_role(equipment.role).to_owned());
        item.height_u = Some(equipment.height_u);
        item.part = equipment.part.clone();
        instances.push(BomInstance::new(&equipment.path, item)?);
    }

    let panel_ids: BTreeSet<&str> = view.panels.iter().map(|panel| panel.id.as_str()).collect();
    for panel in &view.panels {
        let back_positions = panel.back_positions.unwrap_or(panel.positions);
        let front = (0..panel.positions)
            .map(|position| panel.front_connector_type_at(position))
            .collect::<Option<Vec<_>>>()
            .with_context(|| format!("panel '{}' front profile is incomplete", panel.id))?;
        let back = (0..back_positions)
            .map(|position| panel.back_connector_type_at(position))
            .collect::<Option<Vec<_>>>()
            .with_context(|| format!("panel '{}' back profile is incomplete", panel.id))?;
        let mut item = line("patch_panel_chassis");
        item.specification = Some(panel.panel_type.clone());
        item.connector_a = Some(connector_profile(front));
        item.connector_b = Some(connector_profile(back));
        item.part = indexed_parts
            .get(&("patch_panel_chassis", panel.id.as_str()))
            .copied()
            .cloned();
        instances.push(BomInstance::new(&panel.id, item)?);
    }
    for row in &view.bom {
        if !matches!(
            row.category.as_str(),
            "patch_panel_module" | "patch_panel_accessory"
        ) {
            continue;
        }
        anyhow::ensure!(
            panel_ids.contains(row.component.as_str()),
            "materialized BOM row '{}' names no panel '{}'",
            row.id,
            row.component
        );
        let mut item = line(&row.category);
        item.part = Some(row.part.clone());
        instances.push(BomInstance::new(&row.component, item)?);
    }
    for (category, component) in indexed_parts.keys() {
        let known = match *category {
            "rack" => view.racks.iter().any(|rack| rack.id == *component),
            _ => panel_ids.contains(component),
        };
        anyhow::ensure!(
            known,
            "materialized BOM {category} row names no view component '{component}'"
        );
    }

    // RT-ARCH-105 schema 2: members of a purchased membership assembly are
    // bought with the assembly and never again as cables.
    let cable_ids: BTreeSet<&str> = view.cables.iter().map(|cable| cable.id.as_str()).collect();
    let mut purchased_members = BTreeSet::new();
    for assembly in view.cable_assemblies.iter().filter(|a| a.part.is_some()) {
        for member in &assembly.members {
            anyhow::ensure!(
                cable_ids.contains(member.segment_cable_id.as_str()),
                "purchased cable assembly '{}' member '{}' names no view cable",
                assembly.id,
                member.segment_cable_id
            );
            purchased_members.insert(member.segment_cable_id.as_str());
        }
    }
    for cable in &view.cables {
        if purchased_members.contains(cable.id.as_str()) {
            continue;
        }
        let facts = facts.context("a cable needs the facts of its view")?;
        let connector_a = facts.connector_type(view, &cable.connector_a)?;
        let connector_b = facts.connector_type(view, &cable.connector_b)?;
        let mut item = line("cable");
        item.connector_a = Some(connector_profile([connector_a]));
        item.connector_b = Some(connector_profile([connector_b]));
        item.medium = Some(cable.medium);
        item.strands = Some(u32::from(cable.strand_count));
        item.length_m = cable.length_m;
        item.part = cable.part.clone();
        instances.push(BomInstance::new(&cable.id, item)?);
    }

    for assembly in &view.cable_assemblies {
        // RT-ARCH-105: an unpurchased membership assembly only groups its
        // members, which are bought as cables above (the engine BOM keeps
        // their rows). Billing the grouping too would count it twice.
        if assembly.part.is_none() && !assembly.members.is_empty() {
            continue;
        }
        let (common, others) = assembly
            .terminals
            .split_first()
            .with_context(|| format!("cable assembly '{}' has no terminals", assembly.id))?;
        let mut item = line("cable_assembly");
        item.connector_a = Some(connector_profile([common
            .connector_type
            .as_deref()
            .unwrap_or("none")]));
        item.connector_b =
            Some(connector_profile(others.iter().map(|terminal| {
                terminal.connector_type.as_deref().unwrap_or("none")
            })));
        item.medium = Some(assembly.medium);
        if !assembly.strands.is_empty() {
            item.strands = Some(
                u32::try_from(assembly.strands.len())
                    .context("cable assembly strand count exceeds u32")?,
            );
        }
        item.length_m = assembly.length_nm.map(fabric_model::Length::meters);
        item.part = assembly.part.clone();
        instances.push(BomInstance::new(&assembly.id, item)?);
    }

    // The engine never lists transceivers in view.bom, so they stay out of
    // the comparison below.
    let mut transceivers = Vec::new();
    for transceiver in &view.transceivers {
        let mut item = line("transceiver");
        item.specification = transceiver.catalog_ref.clone();
        item.form_factor = transceiver.form_factor.clone();
        item.capacity_bps = Some(transceiver.capacity_bps);
        if !transceiver.connector_types.is_empty() {
            item.connector_a = Some(connector_profile(
                transceiver.connector_types.iter().map(String::as_str),
            ));
        }
        item.part = transceiver.part.clone();
        transceivers.push(BomInstance::new(&transceiver.id, item)?);
    }

    // Fail closed unless the bound instances are exactly the engine BOM.
    let mut expected = BTreeMap::<(String, String), i64>::new();
    for row in &view.bom {
        *expected
            .entry((row.component.clone(), exact_part_json(&row.part)?))
            .or_default() += 1;
    }
    for instance in &instances {
        if let Some(part) = &instance.item.part {
            *expected
                .entry((instance.component.clone(), exact_part_json(part)?))
                .or_default() -= 1;
        }
    }
    let mut unaccounted = expected
        .iter()
        .filter(|(_, count)| **count != 0)
        .map(|((component, _), count)| {
            if *count > 0 {
                format!("materialized BOM row for '{component}' has no purchasable component")
            } else {
                format!("bound component '{component}' has no materialized BOM row")
            }
        })
        .peekable();
    if unaccounted.peek().is_some() {
        anyhow::bail!(
            "BOM enumeration disagrees with the materialized BOM: {}",
            unaccounted.collect::<Vec<_>>().join("; ")
        );
    }

    instances.extend(transceivers);
    Ok(instances)
}

fn optional<T: ToString>(value: Option<T>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

/// Printed cells of a line, without the quantity.
fn identity_cells(line: &BomLine) -> Vec<String> {
    let part = line.part.as_ref();
    vec![
        line.category.clone(),
        optional(line.specification.as_deref()),
        if part.is_some() { "bound" } else { "unbound" }.to_owned(),
        optional(part.map(|p| p.manufacturer.as_str())),
        optional(part.map(|p| p.part_number.as_str())),
        optional(part.and_then(|p| p.model.as_deref())),
        optional(part.and_then(|p| p.vendor.as_deref())),
        optional(part.and_then(|p| p.sku.as_deref())),
        optional(part.map(|p| p.uom.as_str())),
        optional(line.role.as_deref()),
        optional(line.connector_a.as_deref()),
        optional(line.connector_b.as_deref()),
        optional(line.medium),
        optional(line.strands),
        optional(line.length_m),
        optional(line.form_factor.as_deref()),
        optional(
            line.capacity_bps
                .map(fabric_model::breakout::exact_gbps_display),
        ),
        optional(line.height_u),
    ]
}

/// The printed identity of a line as bytes that sort as the identity cells do (`\0` between
/// cells), for the external sort of the validated BOM.
pub(crate) fn identity_key(line: &BomLine) -> String {
    identity_cells(line).join("\0")
}

/// The purchasable items of the rows of one term (RT-ARCH-1030), each with the path of its
/// component in the term's own frame (the leading `/` stands for the term's placement).
pub fn term_part_items(fabric: &fabric_model::FabricDef) -> Result<Vec<(String, BomLine)>> {
    Ok(part_instances_of_slice(fabric)?
        .into_iter()
        .map(|instance| (instance.component, instance.item))
        .collect())
}

/// A plain description of a line for buyers (RT-ARCH-771): the bound part's
/// description when it has one, then the device specification's source title
/// (its display name, so a host and a XIAO board are told apart, XIAO w2),
/// otherwise words built from the printed identity (`leaf switch`,
/// `compute node`, `2-strand fiber cable 3.5 m`). Built words never contain a
/// comma; authored text may, and the CSV writer quotes it.
/// It is a function of the grouping key and of metadata that agrees within a
/// line, so it never splits or merges rows.
pub(crate) fn description(line: &BomLine) -> String {
    if let Some(text) = line
        .part
        .as_ref()
        .and_then(|part| part.description.as_deref())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .or(line.title.as_deref())
    {
        return text.to_owned();
    }
    let with_role = |noun: &str| match line.role.as_deref() {
        Some(role) => format!("{role} {noun}"),
        None => noun.to_owned(),
    };
    let cabling = |noun: &str| {
        let mut words = Vec::new();
        if let Some(strands) = line.strands {
            words.push(format!("{strands}-strand"));
        }
        if let Some(medium) = line.medium {
            words.push(medium.to_string());
        }
        words.push(noun.to_owned());
        words.push(match line.length_m {
            Some(length) => format!("{length} m"),
            None => "of unknown length".to_owned(),
        });
        words.join(" ")
    };
    match line.category.as_str() {
        "switch" => with_role("switch"),
        "gpu" => with_role("GPU"),
        "nvswitch" => with_role("NVSwitch"),
        "compute" => "compute node".to_owned(),
        "rack" => match line.height_u {
            Some(height) => format!("{height}U equipment rack"),
            None => "equipment rack".to_owned(),
        },
        "rack_equipment" => with_role("rack equipment"),
        "patch_panel_chassis" => "patch panel chassis".to_owned(),
        "patch_panel_module" => "patch panel module".to_owned(),
        "patch_panel_accessory" => "patch panel accessory".to_owned(),
        "cable" => cabling("cable"),
        "cable_assembly" => cabling("cable assembly"),
        "transceiver" => match line.form_factor.as_deref() {
            Some(form_factor) => format!("{form_factor} transceiver"),
            None => "transceiver".to_owned(),
        },
        other => other.replace('_', " "),
    }
}

/// One `bom.csv` record: [`BOM_COLUMNS`] in order.
pub(crate) fn bom_record(line: &BomLine) -> Vec<String> {
    let mut cells = identity_cells(line);
    cells.insert(1, description(line));
    cells.push(line.quantity.to_string());
    cells
}

/// The printed identity of a line, comma-joined, for error messages.
pub(crate) fn line_label(line: &BomLine) -> String {
    identity_cells(line).join(",")
}

/// Unprinted metadata that must agree within one line: the part's
/// description, tags and price, and the specification title.
fn unprinted_metadata(item: &BomLine) -> Result<String> {
    let part = match item.part.as_ref() {
        Some(part) => serde_json::to_string(&(
            &part.description,
            &part.tags,
            part.unit_price.map(f64::to_bits),
            &part.currency,
        ))?,
        None => String::new(),
    };
    Ok(match &item.title {
        Some(title) => serde_json::to_string(&(part, title))?,
        None => part,
    })
}

/// The purchasable components of the rows of one term (RT-ARCH-1030): the same identities
/// [`bom_instances`] gives for a view, read from the rows themselves. A term's rows hold no cable
/// and no connector; its cables are counted from its cable rows.
fn part_instances_of_slice(fabric: &fabric_model::FabricDef) -> Result<Vec<BomInstance>> {
    use fabric_model::schema::NodeKind;
    let mut instances = Vec::new();
    let mut device = |path: &str, kind: NodeKind, tier: Option<&str>, part: Option<&PartSpec>| {
        let category = device_category(&kind).ok_or_else(|| {
            anyhow::anyhow!("BOM has no category for device '{path}' of kind {kind:?}")
        })?;
        let mut item = line(category);
        let hardware = fabric.device_hardware_facts.get(path);
        item.specification = hardware.map(|facts| facts.specification_id.clone());
        item.title = hardware
            .and_then(|facts| facts.source.as_ref())
            .map(|source| source.title.trim().to_owned())
            .filter(|title| !title.is_empty());
        if category != "compute" {
            item.role = tier.map(str::to_owned);
        }
        item.part = part.cloned();
        instances.push(BomInstance::new(path, item)?);
        Ok::<(), anyhow::Error>(())
    };
    let switch_kind = |path: &str| {
        fabric
            .auxiliary_switch_kinds
            .get(path)
            .cloned()
            .unwrap_or(NodeKind::Switch)
    };
    for switch in fabric
        .switches
        .iter()
        .chain(fabric.groups.iter().flat_map(|group| &group.switches))
    {
        device(
            &switch.path,
            switch_kind(&switch.path),
            Some(&switch.tier),
            switch.part.as_ref(),
        )?;
    }
    for compute in fabric
        .computes
        .iter()
        .chain(fabric.groups.iter().flat_map(|group| &group.computes))
    {
        device(
            &compute.path,
            NodeKind::Compute,
            None,
            compute.part.as_ref(),
        )?;
    }
    for rack in &fabric.racks {
        let mut item = line("rack");
        item.specification = Some(rack.rack_type.clone());
        item.part = rack.part.clone();
        instances.push(BomInstance::new(&rack.id, item)?);
    }
    for equipment in &fabric.rack_equipment {
        let mut item = line("rack_equipment");
        item.role = Some(rack_equipment_role(equipment.role).to_owned());
        item.height_u = Some(equipment.height_u);
        item.part = equipment.part.clone();
        instances.push(BomInstance::new(&equipment.path, item)?);
    }
    for panel in &fabric.panels {
        let schedule = panel.wiring.as_ref().and_then(|wiring| wiring.schedule());
        let back_positions = panel.back_positions.unwrap_or(panel.positions);
        let front = (0..panel.positions).map(|position| match schedule {
            Some(segments) => segments
                .get(position as usize)
                .map(|segment| segment.front_connector.as_str()),
            None => Some(
                panel
                    .front_connector
                    .as_deref()
                    .unwrap_or(&panel.connector_type),
            ),
        });
        let back = (0..back_positions).map(|position| match schedule {
            Some(segments) => fabric_model::schema::schedule_segment_for_back(segments, position)
                .map(|segment| segment.back_connector.as_str()),
            None => Some(
                panel
                    .back_connector
                    .as_deref()
                    .unwrap_or(&panel.connector_type),
            ),
        });
        let front = front
            .collect::<Option<Vec<_>>>()
            .with_context(|| format!("panel '{}' front profile is incomplete", panel.id))?;
        let back = back
            .collect::<Option<Vec<_>>>()
            .with_context(|| format!("panel '{}' back profile is incomplete", panel.id))?;
        let mut item = line("patch_panel_chassis");
        item.specification = Some(panel.panel_type.clone());
        item.connector_a = Some(connector_profile(front));
        item.connector_b = Some(connector_profile(back));
        item.part = panel.part.clone();
        instances.push(BomInstance::new(&panel.id, item)?);
        for part in &panel.modules {
            let mut item = line("patch_panel_module");
            item.part = Some(part.clone());
            instances.push(BomInstance::new(&panel.id, item)?);
        }
        for part in &panel.accessories {
            let mut item = line("patch_panel_accessory");
            item.part = Some(part.clone());
            instances.push(BomInstance::new(&panel.id, item)?);
        }
    }
    for transceiver in &fabric.transceivers {
        let mut item = line("transceiver");
        item.specification = transceiver.catalog_ref.clone();
        item.form_factor = transceiver.form_factor.clone();
        item.capacity_bps = Some(transceiver.capacity_bps);
        if !transceiver.connector_types.is_empty() {
            item.connector_a = Some(connector_profile(
                transceiver.connector_types.iter().map(String::as_str),
            ));
        }
        item.part = transceiver.part.clone();
        instances.push(BomInstance::new(&transceiver.id, item)?);
    }
    Ok(instances)
}

/// The parts one term places itself, as the rows of a one-placement slice of that term alone, and
/// how many times the term is placed in its context (RT-ARCH-1030).
pub struct TermParts<'a> {
    pub slice: &'a fabric_model::FabricDef,
    pub placements: u64,
}

/// One kind of cable of a term: its printed identity (a [`BomLine`] with category `cable`) and how
/// many such cables the term holds in one placement.
pub struct TermCables {
    pub component: String,
    pub line: BomLine,
    pub per_placement: u64,
    pub placements: u64,
}

/// The `bom.csv` lines of a term model, aggregated per term times its placements: the part tables
/// of each term are counted once from its part view, each cable kind once from its rows, and every
/// count is multiplied by the placements of the term. Nothing is listed per placement.
pub fn term_bom_lines(parts: &[TermParts<'_>], cables: &[TermCables]) -> Result<Vec<BomLine>> {
    let mut instances = Vec::new();
    for term in parts {
        for mut instance in part_instances_of_slice(term.slice)? {
            instance.item.quantity = instance
                .item
                .quantity
                .checked_mul(term.placements)
                .context("BOM quantity overflow")?;
            instances.push(instance);
        }
    }
    for kind in cables {
        let mut item = kind.line.clone();
        item.quantity = kind
            .per_placement
            .checked_mul(kind.placements)
            .context("BOM quantity overflow")?;
        instances.push(BomInstance {
            component: kind.component.clone(),
            item,
        });
    }
    bom_lines(&instances)
}

/// The bytes of `bom.csv` for `lines`.
pub fn bom_csv_bytes(lines: &[BomLine]) -> Result<Vec<u8>> {
    let mut wtr = csv::Writer::from_writer(Vec::new());
    wtr.write_record(BOM_COLUMNS)?;
    for line in lines {
        wtr.write_record(bom_record(line))?;
    }
    wtr.into_inner().context("Failed to finalize BOM bytes")
}

/// Group instances on exactly their printed identity.
pub(crate) fn bom_lines(instances: &[BomInstance]) -> Result<Vec<BomLine>> {
    let mut lines = BTreeMap::<Vec<String>, (BomLine, String, &str)>::new();
    for instance in instances {
        let key = identity_cells(&instance.item);
        let metadata = unprinted_metadata(&instance.item)?;
        match lines.get_mut(&key) {
            Some((line, first_metadata, first_component)) => {
                if *first_metadata != metadata {
                    anyhow::bail!(
                        "BOM components '{}' and '{}' print as one {} line but disagree on part \
                         description, tags, unit price or currency, or on specification title",
                        first_component,
                        instance.component,
                        line.category
                    );
                }
                line.quantity = line
                    .quantity
                    .checked_add(instance.item.quantity)
                    .context("BOM quantity overflow")?;
            }
            None => {
                let mut line = instance.item.clone();
                line.part = line.part.map(|part| part.with_qty(1));
                lines.insert(key, (line, metadata, instance.component.as_str()));
            }
        }
    }
    Ok(lines.into_values().map(|(line, ..)| line).collect())
}
