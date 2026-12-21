//! `artifacts` from the term model (RT-ARCH-1030, slice B10a): no flat `FabricDef` of the design.
//!
//! The bill of materials is aggregated per term times its placements: each term's part rows are
//! made into a one-placement view of that term alone (its own rows, never its cells), counted once
//! and multiplied by the placements of the term.
use anyhow::{Context, Result};
use fabric_artifacts::{TermCables, TermParts};
use fabric_engine::build::LocalCell;
use fabric_model::normalized::{Model, Placement, RowKey, Table, TermKey};
use fabric_model::FabricDef;
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
thread_local! {
    pub(crate) static CABLE_FILE_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static VALIDATED_BOM_ROUTE_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The tables that make a term have parts of its own.
const CORE_TABLES: &[Table] = &[
    Table::Switches,
    Table::Computes,
    Table::Racks,
    Table::RackEquipment,
    Table::Panels,
    Table::Transceivers,
];

/// The tables that hold the parts a term places itself.
const PART_TABLES: &[Table] = &[
    Table::Switches,
    Table::Computes,
    Table::Racks,
    Table::RackEquipment,
    Table::Panels,
    Table::Transceivers,
    Table::DeviceHardwareFacts,
    Table::ComponentStandIns,
    Table::ComponentOmissions,
    Table::AuxiliarySwitchKinds,
];

/// The root facts a part slice keeps: the small facts of the design as a whole. The per-connector
/// facts are not a part's.
const SLICE_ROOT_FACTS: &[&str] = &["format", "name", "groups", "switch_tiers", "units"];

/// A model of `term` alone, placed once at the root: its own part rows and nothing below it.
fn part_slice(model: &Model, term: TermKey) -> Option<Model> {
    let rows: BTreeMap<RowKey<TermKey>, serde_json::Value> = model
        .rows
        .iter()
        .filter(|(key, _)| key.term == term && PART_TABLES.contains(&key.table))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    if !rows.keys().any(|key| CORE_TABLES.contains(&key.table)) {
        return None;
    }
    let present: BTreeSet<Table> = rows.keys().map(|key| key.table).collect();
    let mut stated = model.terms.get(&term)?.clone();
    stated.variant_of = None;
    stated.reason = None;
    Some(Model {
        terms: BTreeMap::from([(term, stated)]),
        placements: vec![Placement {
            parent: None,
            local: String::new(),
            term,
        }],
        placement_counts: BTreeMap::from([(term, 1)]),
        variant_contexts: BTreeMap::new(),
        rows,
        cells: BTreeMap::new(),
        placement_overrides: Vec::new(),
        root: term,
        root_facts: model
            .root_facts
            .iter()
            .filter(|(name, _)| SLICE_ROOT_FACTS.contains(&name.as_str()))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        present,
        orders: model.orders.clone(),
        components_indexed: false,
        ranks: BTreeMap::new(),
        context_overrides: Vec::new(),
        contexts: Default::default(),
    })
}

/// The rows of one placement of `term` as a flat model of the term alone, with how many times the
/// term is placed. The input is one term's own rows, never the model.
pub(crate) fn part_fabric(model: &Model, term: TermKey) -> Result<Option<(FabricDef, u64)>> {
    let Some(slice) = part_slice(model, term) else {
        return Ok(None);
    };
    let fabric = fabric_engine::normalize::expand(&slice)
        .with_context(|| format!("the part rows of term {} are not a model", term.0))?;
    let placements = model.placement_counts.get(&term).copied().unwrap_or(0);
    let placements = u64::try_from(placements).context("a term is placed more than u64 times")?;
    Ok(Some((fabric, placements)))
}

/// The lines of `bom.csv` of the model: parts per term times placements, plus `cables`.
pub(crate) fn term_bom_lines(
    model: &Model,
    cables: &[TermCables],
) -> Result<Vec<fabric_artifacts::BomLine>> {
    let mut views = Vec::new();
    for term in model.terms.keys() {
        if let Some(slice) = part_fabric(model, *term)? {
            views.push(slice);
        }
    }
    let parts: Vec<TermParts<'_>> = views
        .iter()
        .map(|(slice, placements)| TermParts {
            slice,
            placements: *placements,
        })
        .collect();
    fabric_artifacts::term_bom_lines(&parts, cables)
}

/// The cable kinds of the model, one per cable row, each with the placements of the term that
/// holds it: the cable's printed identity from its type (the connectors of its two ends, medium,
/// strands, authored length, part), counted by multiplication.
pub(crate) fn term_cable_kinds(model: &Model) -> Result<Vec<TermCables>> {
    use fabric_engine::build::routes::CableTypeRow;
    let mut types: BTreeMap<&str, CableTypeRow> = BTreeMap::new();
    for (key, value) in &model.rows {
        if key.table == Table::CableTypes {
            let label = &model.terms[&key.term].label;
            let row: CableTypeRow = serde_json::from_value(value.clone())
                .with_context(|| format!("cable type {label} is not a row"))?;
            types.insert(label.as_str(), row);
        }
    }
    let mut kinds = Vec::new();
    for (key, value) in &model.rows {
        if key.table != Table::Cables {
            continue;
        }
        let name = value["cable_type"]
            .as_str()
            .context("a cable row names no type")?;
        let ty = types
            .get(name)
            .with_context(|| format!("cable type {name} has no row"))?;
        let placements = model.placement_counts.get(&key.term).copied().unwrap_or(0);
        kinds.push(TermCables {
            component: format!("{}/{}", model.terms[&key.term].label, key.key),
            line: cable_line(ty, name)?,
            per_placement: ty
                .harness
                .as_ref()
                .and_then(|harness| harness.template.part.as_ref())
                .map_or(1, |part| u64::from(part.qty)),
            placements: u64::try_from(placements).context("a term is placed too often")?,
        });
    }
    Ok(kinds)
}

/// The terms along `chain` from the root, one more than the chain has cells.
fn terms_along(model: &Model, chain: &[LocalCell]) -> Vec<TermKey> {
    use fabric_engine::build::wiring::Structure;
    let mut terms = vec![model.root];
    for cell in chain {
        let term = *terms.last().expect("a root");
        terms.push(model.child(term, *cell));
    }
    terms
}

/// The row of `table` that names the part at the flat path `path` below the cells `chain`: the
/// deepest term along the chain whose placement is a prefix of `path` holds it, keyed by the
/// path relative to that placement (absolute at the root). Returns the row and the flat path of
/// the placement that holds it.
fn row_naming<'m>(
    model: &'m Model,
    chain: &[LocalCell],
    table: Table,
    path: &str,
) -> Option<(&'m serde_json::Value, String)> {
    use fabric_engine::build::wiring::Structure;
    let terms = terms_along(model, chain);
    for depth in (0..=chain.len()).rev() {
        let holder = depth
            .checked_sub(1)
            .map(|last| {
                chain[..=last]
                    .iter()
                    .zip(&terms)
                    .map(|(cell, term)| model.render_cell(*term, *cell))
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .unwrap_or_default();
        let key = if depth == 0 {
            path.to_owned()
        } else {
            match fabric_model::normalized::relativize_str(path, &holder) {
                Some(key) => key,
                None => continue,
            }
        };
        let found = model.rows.get(&RowKey {
            term: terms[depth],
            table,
            key,
        });
        if let Some(value) = found {
            return Some((value, holder));
        }
    }
    None
}

/// The exposed hierarchy owner of a physical terminal. A part such as a standalone UPS
/// may have terminal rows without being its own hierarchy node.
fn hierarchy_owner(model: &Model, end: &fabric_engine::build::routes::CableEnd) -> String {
    use fabric_engine::build::wiring::Structure;

    let mut terminal_owner = None;
    let mut holder = String::new();
    let mut cell = end.owner_chain.iter();
    let mut term = model.root;
    loop {
        let rows = |table| {
            let start = RowKey {
                term,
                table,
                key: String::new(),
            };
            model
                .rows
                .range(start..)
                .take_while(move |(key, _)| key.term == term && key.table == table)
        };
        if rows(Table::GraphHierarchy).any(|(_, row)| {
            row["path"].as_str().is_some_and(|path| {
                fabric_model::normalized::absolutize_str(path, &holder) == end.owner
            })
        }) {
            return end.owner.clone();
        }
        for (_, row) in rows(Table::TopoInstances) {
            let Some(owner) = row["owner_path"].as_str() else {
                continue;
            };
            let owner = fabric_model::normalized::absolutize_str(owner, &holder);
            let matches = row["fabric_terminals"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|terminal| {
                    let (Some(component), Some(port)) =
                        (terminal["component"].as_str(), terminal["port"].as_str())
                    else {
                        return false;
                    };
                    let path = fabric_model::internal_graph::component_path(&owner, component);
                    path == end.owner
                        && end
                            .port
                            .strip_prefix(&path)
                            .and_then(|rest| rest.strip_prefix('/'))
                            .is_some_and(|rest| {
                                rest == fabric_model::identifier_escape::escape(port)
                            })
                });
            if matches {
                terminal_owner = Some(owner);
            }
        }
        let Some(&next) = cell.next() else {
            break;
        };
        if !holder.is_empty() {
            holder.push('/');
        }
        holder.push_str(&model.render_cell(term, next));
        term = model.child(term, next);
    }
    terminal_owner.unwrap_or_else(|| end.owner.clone())
}

/// The rack and rack unit of a cable end: the exact rack placement of its owner, else the rack
/// that carries it with no unit.
fn end_location(model: &Model, owner: &fabric_engine::build::routes::CableEnd) -> (String, String) {
    if let Some((row, holder)) = row_naming(
        model,
        &owner.owner_chain,
        Table::DeviceRackPlacements,
        &owner.owner,
    ) {
        let rack = row["rack_path"].as_str().unwrap_or_default();
        let start = row["start_u"].as_u64().unwrap_or_default();
        return (
            fabric_model::normalized::absolutize_str(rack, &holder),
            start.to_string(),
        );
    }
    (owner.rack.clone().unwrap_or_default(), String::new())
}

fn end_faceplate(model: &Model, owner: &fabric_engine::build::routes::CableEnd) -> String {
    row_naming(
        model,
        &owner.owner_chain,
        Table::PortFaceplateLabels,
        &owner.port,
    )
    .and_then(|(row, _)| row.as_str().map(str::to_owned))
    .unwrap_or_default()
}

fn for_each_assembly(
    model: &Model,
    mut visit: impl FnMut(
        &fabric_model::cable_assembly::CableAssemblyDef,
        &fabric_engine::build::routes::HarnessType,
    ) -> Result<()>,
) -> Result<()> {
    use fabric_engine::build::routes::{for_each_harness_cell, harness_unit, ModelSource};
    let source = ModelSource::new(model, model);
    for_each_harness_cell(model, &mut |path, chain, ty| {
        let unit = harness_unit(&source, chain)?;
        let assembly = unit
            .routes
            .cable_assemblies
            .iter()
            .find(|a| a.id == path)
            .with_context(|| format!("the harness at {path} has no placed assembly"))?;
        visit(
            assembly,
            ty.harness
                .as_ref()
                .context("the cable type has no harness")?,
        )
    })
}

/// A schedule is present only when the model places a cable assembly.
pub(crate) fn has_assemblies(model: &Model) -> bool {
    model.rows.iter().any(|(key, value)| {
        key.table == Table::CableTypes
            && !value["harness"].is_null()
            && model
                .placement_counts
                .get(&key.term)
                .is_some_and(|count| *count > 0)
    })
}

fn assembly_port(
    model: &Model,
    end: &fabric_engine::build::routes::CableEnd,
) -> fabric_artifacts::AssemblyPort {
    let (rack, u) = end_location(model, end);
    fabric_artifacts::AssemblyPort {
        device: end.owner.clone(),
        port: end.port.clone(),
        rack,
        u,
        faceplate: end_faceplate(model, end),
    }
}

/// The same installed leg rows supply the cable schedule and physical work-order labels.
fn placed_assembly_leg_rows(
    model: &Model,
    wires: &fabric_engine::build::routes::PanelWires<'_>,
    codes: &fabric_artifacts::CableLabelCodes,
    assembly: &fabric_model::cable_assembly::CableAssemblyDef,
    legs: &[fabric_model::cable_assembly::AssemblyLeg],
) -> Result<Vec<[String; 18]>> {
    fabric_artifacts::assembly_leg_schedule(
        assembly,
        legs,
        |index| codes.assembly_label(&assembly.id, &index.to_string()),
        |bind, lane| {
            let face = wires.assembly_end(bind)?;
            let end = if face.panel {
                face
            } else {
                wires.assembly_end(lane)?
            };
            Ok(assembly_port(model, &end))
        },
    )
}

pub(crate) fn write_term_assembly_schedule<W: std::io::Write>(model: &Model, out: W) -> Result<W> {
    let wires = fabric_engine::build::routes::PanelWires::new(model);
    let mut writer = fabric_artifacts::AssemblyScheduleWriter::new(out)?;
    for_each_assembly(model, |assembly, _| {
        writer.write(assembly, |bind| {
            Ok(assembly_port(model, &wires.assembly_end(bind)?))
        })
    })?;
    writer.finish()
}

/// Write `cable_schedule.csv` of the model, one row per cable placement in cell order, depth
/// first, as each is made. The labels come from the codes of every cable identity, found first.
pub(crate) fn write_term_cable_schedule<W: std::io::Write>(
    model: &Model,
    out: W,
    spill_parent: &std::path::Path,
    manufacturing: bool,
) -> Result<W> {
    let (schedule, _) = write_term_cable_files::<W, std::io::Sink>(
        model,
        Some((out, manufacturing)),
        None,
        spill_parent,
    )?;
    schedule.context("the schedule was asked for")
}

fn cable_label_codes(
    model: &Model,
    spill_parent: &std::path::Path,
) -> Result<fabric_artifacts::CableLabelCodes> {
    fabric_artifacts::CableLabelCodes::build_mixed_paths(
        |visit| fabric_engine::build::routes::for_each_cable_path(model, visit),
        spill_parent,
    )
}

/// Write `cable_schedule.csv` and `cable_labels.csv` (either or both) in one walk over the cable
/// placements: each placement's row is made once and written as it is made.
pub(crate) fn write_term_cable_files<S: std::io::Write, L: std::io::Write>(
    model: &Model,
    schedule: Option<(S, bool)>,
    labels: Option<L>,
    spill_parent: &std::path::Path,
) -> Result<(Option<S>, Option<L>)> {
    let codes = cable_label_codes(model, spill_parent)?;
    let mut schedule = schedule
        .map(|(out, manufacturing)| fabric_artifacts::ScheduleWriter::new(out, manufacturing))
        .transpose()?;
    let mut labels = labels
        .map(fabric_artifacts::LabelsWriter::new)
        .transpose()?;
    #[cfg(test)]
    CABLE_FILE_WALKS.with(|walks| walks.set(walks.get() + 1));
    fabric_engine::build::routes::for_each_cable_placement(model, &mut |cable| {
        let [a, b] = &cable.ends;
        let [connector_a, connector_b] = &cable.connectors;
        let (a_rack, a_u) = end_location(model, a);
        let (b_rack, b_u) = end_location(model, b);
        let row = fabric_artifacts::ScheduleRow {
            cable_id: cable.path.clone(),
            a_device: hierarchy_owner(model, a),
            a_port: a.port.clone(),
            b_device: hierarchy_owner(model, b),
            b_port: b.port.clone(),
            connector_a: connector_a.connector_type.clone(),
            connector_b: connector_b.connector_type.clone(),
            strands: cable.cable_type.positions.to_string(),
            length_m: fabric_artifacts::length_text(
                connector_a.length_m,
                cable.cable_type.length_unknown.as_deref(),
            ),
            medium: cable.cable_type.medium.to_string(),
            a_rack,
            a_u,
            b_rack,
            b_u,
            a_faceplate: end_faceplate(model, a),
            b_faceplate: end_faceplate(model, b),
        };
        if let Some(writer) = schedule.as_mut() {
            writer.write(&row, &codes)?;
        }
        if let Some(writer) = labels.as_mut() {
            writer.write_cable(&row, &codes)?;
        }
        Ok(())
    })?;
    if has_assemblies(model) {
        let wires = fabric_engine::build::routes::PanelWires::new(model);
        for_each_assembly(model, |assembly, harness| {
            if let Some(writer) = schedule.as_mut() {
                let legs: Vec<_> = harness
                    .legs
                    .iter()
                    .map(|leg| leg.at(&assembly.id))
                    .collect();
                let rows = placed_assembly_leg_rows(model, &wires, &codes, assembly, &legs)?;
                for row in rows {
                    writer.write_assembly_leg(&row)?;
                }
            }
            if let Some(writer) = labels.as_mut() {
                writer.write_assembly(assembly, &codes, |bind| {
                    Ok(assembly_port(model, &wires.assembly_end(bind)?))
                })?;
            }
            Ok(())
        })?;
    }
    Ok((
        schedule.map(|writer| writer.finish()).transpose()?,
        labels.map(|writer| writer.finish()).transpose()?,
    ))
}

/// The printed identity of the cable of type `ty` named `name`: a `cable` line of the bill of
/// materials, its quantity not yet set.
fn cable_line(
    ty: &fabric_engine::build::routes::CableTypeRow,
    name: &str,
) -> Result<fabric_artifacts::BomLine> {
    if let Some(harness) = &ty.harness {
        return Ok(assembly_line(&harness.template));
    }
    anyhow::ensure!(
        ty.length_nm.is_some() || ty.length_unknown.is_some(),
        "a cable without an authored length needs its connector positions (RT-ARCH-1030)"
    );
    let [end_a, end_b] = &ty.ends[..] else {
        anyhow::bail!("cable type {name} has {} ends, not 2", ty.ends.len());
    };
    Ok(fabric_artifacts::BomLine {
        category: "cable".to_owned(),
        specification: None,
        part: ty.part.as_ref().map(|part| part.with_qty(1)),
        role: None,
        connector_a: Some(fabric_artifacts::connector_profile([end_a
            .connector
            .as_str()])),
        connector_b: Some(fabric_artifacts::connector_profile([end_b
            .connector
            .as_str()])),
        medium: Some(ty.medium),
        strands: Some(u32::from(ty.positions)),
        length_m: ty.length_nm.map(|length| length.meters()),
        form_factor: None,
        capacity_bps: None,
        height_u: None,
        title: None,
        quantity: 0,
    })
}

/// The `cable_assembly` line of a harness (an assembly bought as one): the common terminal's
/// connector, the others', medium, strands, length and part, as the flat BOM prints it. A
/// membership grouping without a part is bought as its member cables and has no line.
fn assembly_line(
    assembly: &fabric_model::cable_assembly::CableAssemblyDef,
) -> fabric_artifacts::BomLine {
    let (common, others) = assembly
        .terminals
        .split_first()
        .map_or((None, &[][..]), |(common, others)| (Some(common), others));
    fabric_artifacts::BomLine {
        category: "cable_assembly".to_owned(),
        specification: None,
        part: assembly.part.as_ref().map(|part| part.with_qty(1)),
        role: None,
        connector_a: Some(fabric_artifacts::connector_profile([common
            .and_then(|terminal| terminal.connector_type.as_deref())
            .unwrap_or("none")])),
        connector_b: Some(fabric_artifacts::connector_profile(
            others
                .iter()
                .map(|terminal| terminal.connector_type.as_deref().unwrap_or("none")),
        )),
        medium: Some(assembly.medium),
        strands: (!assembly.strands.is_empty()).then(|| assembly.strands.len() as u32),
        length_m: assembly.length_nm.map(|length| length.meters()),
        form_factor: None,
        capacity_bps: None,
        height_u: None,
        title: None,
        quantity: 0,
    }
}

/// Whether a term, or a cell below it, has part rows of its own.
fn has_parts_below(
    model: &Model,
    term: TermKey,
    memo: &mut std::collections::HashMap<TermKey, bool>,
) -> bool {
    use fabric_engine::build::wiring::Structure;
    if let Some(known) = memo.get(&term) {
        return *known;
    }
    let own = part_slice(model, term).is_some();
    let below = own
        || (0..model.cell_count(term)).any(|index| {
            let child = model.child(term, LocalCell(index as u32));
            has_parts_below(model, child, memo)
        });
    memo.insert(term, below);
    below
}

/// Write `validated_materialized_bom.csv` of the model: one row per component and printed
/// identity, by category and natural path order. Each placement of a term with parts adds its
/// components (the term's rows made once, the paths rewritten per placement), each cable placement
/// its cable; the rows are sorted through the spill, never held.
pub(crate) fn write_term_validated_bom<W: std::io::Write>(
    model: &Model,
    out: W,
    spill_parent: &std::path::Path,
) -> Result<(W, fabric_artifacts::BomCoverage)> {
    write_validated_bom_rows(model, out, spill_parent, false)
}

fn write_validated_bom_rows<W: std::io::Write>(
    model: &Model,
    out: W,
    spill_parent: &std::path::Path,
    schedule_validated: bool,
) -> Result<(W, fabric_artifacts::BomCoverage)> {
    let mut rows = fabric_artifacts::ValidatedBomRows::new(spill_parent)?;
    let mut memo = std::collections::HashMap::new();
    let mut items: std::collections::HashMap<
        TermKey,
        BTreeMap<String, Vec<fabric_artifacts::BomLine>>,
    > = std::collections::HashMap::new();
    fn walk(
        model: &Model,
        term: TermKey,
        holder: &str,
        memo: &mut std::collections::HashMap<TermKey, bool>,
        items: &mut std::collections::HashMap<
            TermKey,
            BTreeMap<String, Vec<fabric_artifacts::BomLine>>,
        >,
        rows: &mut fabric_artifacts::ValidatedBomRows,
    ) -> Result<()> {
        use fabric_engine::build::wiring::Structure;
        if !items.contains_key(&term) {
            let mut by_component: BTreeMap<String, Vec<fabric_artifacts::BomLine>> =
                BTreeMap::new();
            if let Some((fabric, _)) = part_fabric(model, term)? {
                for (component, line) in fabric_artifacts::term_part_items(&fabric)? {
                    by_component.entry(component).or_default().push(line);
                }
            }
            items.insert(term, by_component);
        }
        for (relative, lines) in &items[&term] {
            // A component path is relative to the term's placement (`REL` leads it) or, in the
            // root term, absolute.
            let component = match relative.strip_prefix(fabric_model::normalized::REL) {
                Some(rest) => format!("{holder}{rest}"),
                None => relative.clone(),
            };
            rows.add_component(&component, lines.clone())?;
        }
        for index in 0..model.cell_count(term) {
            let cell = LocalCell(index as u32);
            let child = model.child(term, cell);
            if !has_parts_below(model, child, memo) {
                continue;
            }
            let name = model.render_cell(term, cell);
            let path = if holder.is_empty() {
                name
            } else {
                format!("{holder}/{name}")
            };
            walk(model, child, &path, memo, items, rows)?;
        }
        Ok(())
    }
    walk(model, model.root, "", &mut memo, &mut items, &mut rows)?;
    let mut add_cable = |path: &str, ty: &fabric_engine::build::routes::CableTypeRow| {
        rows.add_component(path, vec![cable_line(ty, path)?])
    };
    if schedule_validated {
        fabric_engine::build::routes::for_each_plain_cable_identity(model, &mut add_cable)?;
    } else {
        #[cfg(test)]
        VALIDATED_BOM_ROUTE_WALKS.with(|walks| walks.set(walks.get() + 1));
        fabric_engine::build::routes::for_each_cable_placement(model, &mut |cable| {
            add_cable(&cable.path, &cable.cable_type)
        })?;
    }
    fabric_engine::build::routes::for_each_harness_cell(model, &mut |path, _, ty| {
        let mut line = cable_line(ty, path)?;
        // The validated BOM counts the assembly's authored part quantity, as the flat one does.
        line.part = ty
            .harness
            .as_ref()
            .and_then(|harness| harness.template.part.clone());
        rows.add_component(path, vec![line])
    })?;
    let coverage = rows.coverage();
    Ok((rows.write(out)?, coverage))
}

fn connector_profiles(
    model: &Model,
) -> Result<BTreeMap<String, fabric_model::breakout::ConnectorSpec>> {
    let mut fabric = FabricDef::default();
    if let Some(authored) = model.root_facts.get("authored_connectors") {
        fabric.authored_connectors =
            serde_json::from_value(authored.clone()).context("the stored authored connectors")?;
    }
    fabric.connector_profiles().context("the connector catalog")
}

/// The contract checks of the cables of the model, once per cable type (RT-ARCH-1030): a cable
/// type states its connectors, medium and authored length once, so the source pair of one cable of
/// the type is the pair of all. The pair becomes a flat model of those two connectors and goes
/// through the flat materialization and its validation, so a violation refuses in flat's words
/// before any artifact is written.
pub(crate) fn check_term_cable_contracts(model: &Model) -> Result<()> {
    let catalog = connector_profiles(model)?;
    let mut first_cells = Vec::new();
    fabric_engine::build::routes::for_each_cable_type_first_cell(model, &mut |chain, _| {
        first_cells.push(chain.to_vec());
        Ok(())
    })?;
    for chain in first_cells {
        let cable = fabric_engine::build::routes::cable_placement_at(model, &chain)?;
        let [a, b] = &cable.connectors;
        fabric_trust::check_source_cable_pair(
            &cable.path,
            &[a, b],
            &catalog,
            cable.cable_type.length_unknown.as_deref(),
            cable.cable_type.polarity,
        )
        .map_err(|unmet| {
            anyhow::anyhow!("materialized view does not realize FabricDef contract: [{unmet:?}]")
        })?;
    }
    Ok(())
}

/// The flat path of the first placement of every term: each term is entered once, through its
/// first placement in cell order, whatever its number of placements.
fn first_placement_holders(model: &Model) -> BTreeMap<TermKey, String> {
    use fabric_engine::build::wiring::Structure;
    fn walk(model: &Model, term: TermKey, holder: &str, holders: &mut BTreeMap<TermKey, String>) {
        for index in 0..model.cell_count(term) {
            let cell = LocalCell(index as u32);
            let child = model.child(term, cell);
            if holders.contains_key(&child) {
                continue;
            }
            let name = model.render_cell(term, cell);
            let path = if holder.is_empty() {
                name
            } else {
                format!("{holder}/{name}")
            };
            holders.insert(child, path.clone());
            walk(model, child, &path, holders);
        }
    }
    let mut holders = BTreeMap::from([(model.root, String::new())]);
    walk(model, model.root, "", &mut holders);
    holders
}

/// The contract checks of the parts of the model, once per term (RT-ARCH-1030): the physical model
/// of every transceiver a term places, checked by the check the flat materialization makes
/// ([`fabric_engine::materialization::validate_transceiver_models`]), the transceivers named by
/// their path at the term's first placement. A term's own rows are the same at every placement,
/// so no placement is visited.
pub(crate) fn check_term_part_contracts(model: &Model) -> Result<()> {
    let catalog = connector_profiles(model)?;
    for (term, holder) in first_placement_holders(model) {
        let Some((fabric, _)) = part_fabric(model, term)? else {
            continue;
        };
        let mut named = fabric_model::FabricDef::default();
        for mut transceiver in fabric.transceivers {
            if let Some(rest) = transceiver.id.strip_prefix(fabric_model::normalized::REL) {
                transceiver.id = format!("{holder}{rest}");
            }
            named.transceivers.push(transceiver);
        }
        fabric_engine::materialization::validate_transceiver_models(&named, &catalog)?;
    }
    Ok(())
}

/// What a sealed term model gives the receipts of its artifact sets: its file digest and id, from
/// the seal.
pub(crate) fn term_upstream(
    term: &fabric_workspace::TermModel,
) -> Result<fabric_artifacts::TermUpstream> {
    let seal = fabric_engine::model_store::Seal::from_json(term.seal_bytes())?;
    Ok(fabric_artifacts::TermUpstream {
        model_sha256: format!("sha256:{}", seal.sha256),
        model_id: seal.model_id,
    })
}

/// The artifact set of a sealed term model (RT-ARCH-1030): every file is made from the stored
/// terms and written to its staging file as it is made, and the contract checks of the cable types
/// and the parts run before the first file. The staging directory is made inside `stage_parent`.
/// A family the term track does not yet stream refuses by name (to be removed before this ships).
pub(crate) fn prepare_term_artifact_set(
    term: &fabric_workspace::TermModel,
    options: &fabric_artifacts::ArtifactOptions,
    plan: Option<&fabric_reconcile::receipt::ValidatedReconcilePlan>,
    classification: Option<&fabric_artifacts::PlannedChangeClassification>,
    pricing: Option<&fabric_artifacts::PricingInput<'_>>,
    caller_files: &[fabric_artifacts::CallerArtifactFile],
    stage_parent: &std::path::Path,
) -> Result<fabric_artifacts::PreparedArtifactSet> {
    use fabric_artifacts::TermSetBuilder;
    let upstream = term_upstream(term)?;
    let model = &term.facts().model;
    check_term_cable_contracts(model)?;
    check_term_part_contracts(model)?;
    std::fs::create_dir_all(stage_parent)
        .with_context(|| format!("create {}", stage_parent.display()))?;
    let mut set = TermSetBuilder::new(&upstream, options, stage_parent)?;
    let inputs = TermSetBuilder::VIEW_INPUTS;
    if options.cable_schedule {
        if options.labels {
            set.add_cable_schedule_and_labels(|schedule, labels| {
                write_term_cable_files(model, Some((schedule, false)), Some(labels), stage_parent)
                    .map(|_| ())
            })?;
        } else {
            set.add_streamed(
                "cable_schedule.csv",
                fabric_artifacts::CABLE_SCHEDULE_SCHEMA_KIND,
                None,
                &inputs,
                |out| write_term_cable_schedule(model, out, stage_parent, false).map(|_| ()),
            )?;
        }
        if has_assemblies(model) {
            set.add_streamed(
                "cable_assembly_schedule.csv",
                fabric_artifacts::CABLE_ASSEMBLY_SCHEDULE_SCHEMA_KIND,
                None,
                &inputs,
                |out| write_term_assembly_schedule(model, out).map(|_| ()),
            )?;
        }
    }
    let lines = if options.bom || pricing.is_some() {
        let cables = term_cable_kinds(model)?;
        Some(term_bom_lines(model, &cables)?)
    } else {
        None
    };
    if let (Some(pricing), Some(lines)) = (pricing, &lines) {
        set.add_costed_bom(lines, pricing)?;
    }
    if options.bom {
        let lines = lines.as_deref().unwrap_or_default();
        set.add_bytes(
            "bom.csv",
            fabric_artifacts::BOM_SCHEMA_KIND,
            fabric_artifacts::bom_csv_bytes(lines)?,
            &inputs,
        )?;
        let mut coverage = fabric_artifacts::BomCoverage::default();
        let validated = set.add_streamed(
            "validated_materialized_bom.csv",
            fabric_artifacts::VALIDATED_MATERIALIZED_BOM_SCHEMA_KIND,
            None,
            &inputs,
            |out| {
                // A requested schedule reaches this point only after resolving all the cable
                // placements in this model. The BOM needs only their paths and authored types.
                (_, coverage) =
                    write_validated_bom_rows(model, out, stage_parent, options.cable_schedule)?;
                Ok(())
            },
        )?;
        set.set_bom_coverage(coverage);
        set.add_validated_bom_receipt(&upstream, &validated)?;
    }
    if options.labels && !options.cable_schedule {
        set.add_streamed(
            "cable_labels.csv",
            fabric_artifacts::CABLE_LABELS_SCHEMA_KIND,
            None,
            &inputs,
            |out| {
                write_term_cable_files::<std::io::Sink, _>(model, None, Some(out), stage_parent)
                    .map(|_| ())
            },
        )?;
    }
    if options.face_sheets {
        add_term_face_sheets(model, &mut set)?;
    }
    if options.work_orders {
        add_term_work_orders(term, &mut set, plan, classification, stage_parent)?;
    }
    set.add_caller_files(caller_files)?;
    set.finish()
}

/// Add the face sheet of every panel placement of the model to `set`, each written to its staging
/// file as its positions are resolved: a position resolves the cable on its terminal from that
/// cable's own lanes, and nothing is held between panels.
pub(crate) fn add_term_face_sheets(
    model: &Model,
    set: &mut fabric_artifacts::TermSetBuilder,
) -> Result<()> {
    let wires = fabric_engine::build::routes::PanelWires::new(model);
    let mut memo = std::collections::HashMap::new();
    let mut panels: std::collections::HashMap<TermKey, Vec<fabric_model::PatchPanelDef>> =
        std::collections::HashMap::new();
    #[allow(clippy::too_many_arguments)]
    fn walk(
        model: &Model,
        wires: &fabric_engine::build::routes::PanelWires<'_>,
        term: TermKey,
        holder: &str,
        chain: &mut Vec<LocalCell>,
        memo: &mut std::collections::HashMap<TermKey, bool>,
        panels: &mut std::collections::HashMap<TermKey, Vec<fabric_model::PatchPanelDef>>,
        set: &mut fabric_artifacts::TermSetBuilder,
    ) -> Result<()> {
        use fabric_engine::build::wiring::Structure;
        if !panels.contains_key(&term) {
            let own = match part_fabric(model, term)? {
                Some((fabric, _)) => fabric.panels,
                None => Vec::new(),
            };
            panels.insert(term, own);
        }
        let own = panels[&term].clone();
        for panel in &own {
            add_panel_sheet(model, wires, holder, chain, panel, set)?;
        }
        for index in 0..model.cell_count(term) {
            let cell = LocalCell(index as u32);
            let child = model.child(term, cell);
            if !has_parts_below(model, child, memo) {
                continue;
            }
            let name = model.render_cell(term, cell);
            let path = if holder.is_empty() {
                name
            } else {
                format!("{holder}/{name}")
            };
            chain.push(cell);
            walk(model, wires, child, &path, chain, memo, panels, set)?;
            chain.pop();
        }
        Ok(())
    }
    walk(
        model,
        &wires,
        model.root,
        "",
        &mut Vec::new(),
        &mut memo,
        &mut panels,
        set,
    )
}

/// The path of a row's part under the placement at `holder`: `REL` leads a path relative to it.
fn absolute_under(holder: &str, path: &str) -> String {
    match path.strip_prefix(fabric_model::normalized::REL) {
        Some(rest) => format!("{holder}{rest}"),
        None => path.to_owned(),
    }
}

fn add_panel_sheet(
    model: &Model,
    wires: &fabric_engine::build::routes::PanelWires<'_>,
    holder: &str,
    chain: &[LocalCell],
    panel: &fabric_model::PatchPanelDef,
    set: &mut fabric_artifacts::TermSetBuilder,
) -> Result<()> {
    let id = absolute_under(holder, &panel.id);
    let (Some(front), Some(back)) = (&panel.front_ports, &panel.back_ports) else {
        anyhow::bail!(
            "panel {id} has no ordered faces: legacy panels are not yet streamed (RT-ARCH-1030)"
        );
    };
    let front: Vec<String> = front.iter().map(|p| absolute_under(holder, p)).collect();
    let back: Vec<String> = back.iter().map(|p| absolute_under(holder, p)).collect();
    let relative = panel
        .id
        .strip_prefix(fabric_model::normalized::REL)
        .unwrap_or(&panel.id);
    let panel_chain = wires
        .chain_of(chain, relative)
        .with_context(|| format!("panel {id} names no cell"))?;
    // The rack and rack unit: the exact rack placement, else the rack that holds the panel.
    let (rack, u) = match row_naming(model, &panel_chain, Table::DeviceRackPlacements, &id) {
        Some((row, placed_at)) => (
            absolute_under(&placed_at, row["rack_path"].as_str().unwrap_or_default()),
            row["start_u"].as_u64().unwrap_or_default().to_string(),
        ),
        None => (absolute_under(holder, &panel.rack_id), String::new()),
    };
    let total = panel
        .positions
        .max(panel.back_positions.unwrap_or(panel.positions));
    let side =
        |ports: &[String], count: u32, pos: u32| -> Result<(String, String, String, String)> {
            let Some(port) = ports.get(pos as usize).filter(|_| pos < count) else {
                return Ok(Default::default());
            };
            let faceplate = row_naming(model, &panel_chain, Table::PortFaceplateLabels, port)
                .and_then(|(row, _)| row.as_str().map(str::to_owned))
                .unwrap_or_default();
            let face = port
                .strip_prefix(&format!("{id}/"))
                .with_context(|| format!("face {port} is no face of panel {id}"))?;
            let far = match wires.face_pin(&panel_chain, face)? {
                Some(pin) => wires.far_end(&panel_chain, pin)?,
                None => None,
            };
            let (device, far_port) = far.map(|far| (far.owner, far.port)).unwrap_or_default();
            Ok((port.clone(), faceplate, device, far_port))
        };
    let back_count = panel.back_positions.unwrap_or(panel.positions);
    let rows = (0..total).map(|position| {
        let (front_terminal, front_faceplate, front_device, front_port) =
            side(&front, panel.positions, position)?;
        let (back_terminal, back_faceplate, back_device, back_port) =
            side(&back, back_count, position)?;
        Ok(fabric_artifacts::PanelSheetRow {
            position,
            front_terminal,
            front_faceplate,
            front_device,
            front_port,
            back_terminal,
            back_faceplate,
            back_device,
            back_port,
        })
    });
    set.add_panel_sheet(&id, &rack, &u, rows)
}

/// Add `work_orders.csv` of the plan: its diffs unfold from the plan's runs in natural order,
/// each row naming the designed cable that joins its ports, resolved from that cable's own lanes.
fn add_term_work_orders(
    term: &fabric_workspace::TermModel,
    set: &mut fabric_artifacts::TermSetBuilder,
    plan: Option<&fabric_reconcile::receipt::ValidatedReconcilePlan>,
    classification: Option<&fabric_artifacts::PlannedChangeClassification>,
    stage_parent: &std::path::Path,
) -> Result<()> {
    let model = &term.facts().model;
    let Some(validated) = plan.filter(|validated| !validated.plan().diffs.is_empty()) else {
        // No plan, or a plan with no diff: the set binds the plan if there is one and writes no
        // file, as the flat set does.
        return set.add_work_orders(
            plan,
            classification,
            || anyhow::bail!("no diffs"),
            &mut |_, _| Ok(None),
        );
    };
    let resolver = term.resolver()?;
    let wires = fabric_engine::build::routes::PanelWires::new(model);
    let codes = cable_label_codes(model, stage_parent)?;
    let assembly_routes = has_assemblies(model).then(|| resolver.session());
    let mut designed = |source: &str,
                        destination: &str|
     -> Result<Option<fabric_artifacts::WorkOrderCable>> {
        if let Some(routes) = &assembly_routes {
            let connections = routes.at_port(source)?;
            let Some(conn) = connections.iter().find(|conn| {
                (conn.src_path == source && conn.dst_path == destination)
                    || (conn.dst_path == source && conn.src_path == destination)
            }) else {
                return Ok(None);
            };
            // A route with several segments does not name one physical cable or harness leg.
            let [path] = conn.cables.as_slice() else {
                return Ok(None);
            };
            if let Some((assembly, legs)) = wires.assembly_at_path(path)? {
                for row in placed_assembly_leg_rows(model, &wires, &codes, &assembly, &legs)? {
                    let [id, _, a, _, b, _, _, _, length_m, _, a_label, b_label, ..] = row;
                    let (source_label, destination_label) = if a == source && b == destination {
                        (a_label, b_label)
                    } else if b == source && a == destination {
                        (b_label, a_label)
                    } else {
                        continue;
                    };
                    return Ok(Some(fabric_artifacts::WorkOrderCable {
                        cable_id: id,
                        assembly: Some(assembly.id),
                        source_label,
                        destination_label,
                        length_m,
                    }));
                }
                // A route through a panel is not a physical leg between the logical endpoints.
                return Ok(None);
            }
        }
        let Some((chain, pin)) = wires.port_terminal(source)? else {
            return Ok(None);
        };
        let Some(far) = wires.far_end(&chain, pin)? else {
            return Ok(None);
        };
        if far.port != destination {
            return Ok(None);
        }
        let (near, other) = if far.near_end == 0 {
            ("A", "B")
        } else {
            ("B", "A")
        };
        Ok(Some(fabric_artifacts::WorkOrderCable {
            source_label: codes.label(&far.cable, near)?,
            destination_label: codes.label(&far.cable, other)?,
            length_m: fabric_artifacts::length_text(far.length_m, far.length_unknown.as_deref()),
            cable_id: far.cable,
            assembly: None,
        }))
    };
    let link_scope = validated.receipt().link_scope;
    set.add_work_orders(
        plan,
        classification,
        || {
            Ok(Box::new(
                fabric_reconcile::term_diff::unfold_plan(
                    validated.plan(),
                    &*resolver,
                    None,
                    link_scope,
                )?
                .with_run_identity(),
            ))
        },
        &mut designed,
    )
}
