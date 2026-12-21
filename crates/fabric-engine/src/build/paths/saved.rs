//! Closed path signatures from normalized wire rows.

use super::{flat_of, FlatLink, PathFold, PathInputs, PathTable, PathsOf, StepSig};
use crate::build::{
    internal::LocalPin,
    routes::{CableTypeRow, ModelSource},
    wiring::{Held, Structure, WireSource},
    LocalCell,
};
use crate::model_store::StoredModel;
use crate::term_graph::chains::ChainSource;
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{Table, TermKey};
use fabric_verilog::specification::{ComponentKind, TerminalBinding};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

mod locations;
pub(crate) use locations::{device_pair_bounds, LocatedPairs};

pub type ClosedPathClasses = BTreeMap<TermKey, BTreeMap<FlatLink, u64>>;

pub(crate) struct CheckedPaths {
    pub classes: ClosedPathClasses,
    /// Each device contact can end at most one path in a placement.
    pub unique_contacts: bool,
}

/// Re-derive and verify every stored closed path signature and its per-term count.
/// Unscoped plain cable maps are supported. The fold counts type-local path
/// signatures through their exposed nets without generating cable unit names.
pub fn hold_closed_path_classes(stored: &StoredModel) -> Result<Option<ClosedPathClasses>> {
    hold_closed_path_classes_from(
        stored,
        &[stored.graph.packed("tg_link")],
        &[stored.graph.packed("tg_closed")],
    )
}

/// Hold the selected switch-removal route rows to the scoped wire proof.
/// Mapped cables and harnesses need their exact captured manufacturing type
/// before the closed-path fold may use their lane transitions.
pub(crate) fn hold_switch_path_classes(stored: &StoredModel) -> Result<Option<CheckedPaths>> {
    let model = &stored.model;
    let (has_assemblies, has_mapped_cables) = hold_cable_map_bindings(stored)?;
    let checked_types = has_assemblies || has_mapped_cables;
    if has_assemblies
        && (super::super::routes::prove_cable_rows(stored, true)?.is_none()
            || super::super::assemblies::prove_saved_cable_assemblies(model)?.is_none())
    {
        return Ok(None);
    }
    let links = [stored.graph.packed("tg_link")];
    let closed = [stored.graph.packed("tg_closed")];
    // The physical archive contains primary wiring. Historical archives can
    // additionally claim route classes, which must agree with the same fold.
    let claims = (!links[0].is_empty() || !closed[0].is_empty())
        .then_some((links.as_slice(), closed.as_slice()));
    let Some(classes) = derive_closed_path_classes(stored, claims, checked_types)? else {
        return Ok(None);
    };
    if !has_assemblies && super::super::routes::prove_cable_rows(stored, checked_types)?.is_none() {
        return Ok(None);
    }
    Ok(Some(classes))
}

/// Check installed cable definitions against their bound specification before using their
/// length, connectors or lane transitions. Returns (has harnesses, has binary maps).
pub fn hold_cable_map_bindings(stored: &StoredModel) -> Result<(bool, bool)> {
    use crate::term_graph::direct_lengths::mapped_type_holds;
    use fabric_model::FabricDef;
    let model = &stored.model;
    let cables = model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::CableTypes);
    let has_assemblies = cables.clone().any(|(_, row)| row["harness"].is_object())
        || stored
            .bindings
            .specifications
            .values()
            .any(|spec| spec["cable"]["assembly"].is_object());
    let has_mapped_cables = cables.clone().any(|(_, row)| row["binary_map"].is_object())
        || stored
            .bindings
            .specifications
            .values()
            .any(|spec| spec["cable"]["position_map"].is_object());
    if stored.is_physical() || has_assemblies || has_mapped_cables {
        let mut fabric = FabricDef::default();
        if let Some(connectors) = model.root_facts.get("authored_connectors") {
            fabric.authored_connectors = serde_json::from_value(connectors.clone())?;
        }
        let catalog = fabric
            .checked_connector_catalog()
            .map_err(anyhow::Error::msg)?;
        for (key, row) in cables {
            ensure!(
                stored.bindings.terms.contains_key(&key.term),
                "saved cable type lacks a bound cable specification for '{}'",
                model.terms[&key.term].label
            );
            let cable: CableTypeRow = serde_json::from_value(row.clone())?;
            if !mapped_type_holds(stored, key.term, &cable, &catalog)? {
                let mismatch = format!(
                    "saved cable type '{}' differs from its bound cable map and connector specification",
                    model.terms[&key.term].label,
                );
                if cable.harness.is_some() {
                    // Include the placed strand or connector that fails the assembly check.
                    super::super::assemblies::prove_saved_cable_assemblies(model)
                        .with_context(|| mismatch.clone())?;
                }
                anyhow::bail!(mismatch);
            }
        }
    }

    Ok((has_assemblies, has_mapped_cables))
}

pub(super) fn hold_closed_path_classes_from(
    stored: &StoredModel,
    links: &[crate::term_graph::PackedRows<'_>],
    closed: &[crate::term_graph::PackedRows<'_>],
) -> Result<Option<ClosedPathClasses>> {
    let claims = if links.iter().all(|rows| rows.is_empty()) {
        if !stored.is_physical() || closed.iter().any(|rows| !rows.is_empty()) {
            return Ok(None);
        }
        None
    } else {
        Some((links, closed))
    };
    Ok(derive_closed_path_classes(stored, claims, false)?.map(|paths| paths.classes))
}

type RouteClaims<'a> = (
    &'a [crate::term_graph::PackedRows<'a>],
    &'a [crate::term_graph::PackedRows<'a>],
);

fn derive_closed_path_classes(
    stored: &StoredModel,
    claims: Option<RouteClaims<'_>>,
    checked_types: bool,
) -> Result<Option<CheckedPaths>> {
    let model = &stored.model;
    if !model.placements.is_empty()
        || !model.variant_contexts.is_empty()
        || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
        || model.terms.values().any(|term| term.variant_of.is_some())
    {
        return Ok(None);
    }

    let order = model.terms_bottom_up();
    let Some(mut wires) = SavedPaths::prepare(stored, &order, checked_types)? else {
        return Ok(None);
    };
    let table = PathTable::new();
    let mut derived = ClosedPathClasses::new();
    let mut unique_contacts = true;
    for term in order {
        let paths = PathFold {
            source: &wires,
            table: &table,
            below: wires.below.get(&term).copied().unwrap_or_default(),
        }
        .compute(term)?;
        if unique_contacts {
            // A folded half can leave its child once. Reject repeated pin bindings
            // and child-net aliases before using class counts to infer a per-pin degree.
            let pins = wires.model.pins(term)?;
            unique_contacts = !paths.stats.branched
                && !pins.pin_runs.windows(2).any(|p| {
                    p[0].cell == p[1].cell
                        && u64::from(p[0].pin.0) + p[0].len > u64::from(p[1].pin.0)
                })
                && !pins.up_runs.windows(2).any(|p| {
                    (p[0].cell, p[0].class) == (p[1].cell, p[1].class)
                        && p[0].lo + p[0].len > p[1].lo
                });
        }
        if !paths.closed.is_empty() {
            let classes = derived.entry(term).or_default();
            for &(link, count) in &paths.closed {
                let signature = flat_of(&table, &table.link_sig(link)).canonical();
                *classes.entry(signature).or_default() += count;
            }
        }
        wires.paths.insert(term, paths);
    }

    if let Some((links, closed)) = claims {
        let held = held_classes(links, closed, &wires.types)?;
        ensure!(
            held == derived,
            "the stored closed path classes differ from the normalized wiring derivation"
        );
    }
    Ok(Some(CheckedPaths {
        classes: derived,
        unique_contacts,
    }))
}

#[cfg(test)]
pub(crate) fn closed_flat_oriented_from_stored(
    stored: &StoredModel,
) -> Result<BTreeMap<(FlatLink, Option<bool>), u128>> {
    let model = &stored.model;
    let order = model.terms_bottom_up();
    let mut wires = SavedPaths::prepare(stored, &order, true)?
        .context("invalid cable or panel lanes in saved oriented paths")?;
    let table = PathTable::new_oriented();
    let mut out: BTreeMap<(FlatLink, Option<bool>), u128> = BTreeMap::new();
    for term in order {
        let paths = PathFold {
            source: &wires,
            table: &table,
            below: wires.below.get(&term).copied().unwrap_or_default(),
        }
        .compute(term)?;
        let w = model.placement_counts.get(&term).copied().unwrap_or(0);
        if w > 0 {
            for &(id, a_lt_b, n) in &paths.closed_oriented {
                let key = flat_of(&table, &table.link_sig(id)).canonical_oriented(a_lt_b);
                *out.entry(key).or_default() += u128::from(n) * w;
            }
        }
        wires.paths.insert(term, paths);
    }
    Ok(out)
}

type TerminalBit = (u32, u64, u32);

struct SavedPaths<'a> {
    model: ModelSource<'a>,
    types: BTreeMap<TermKey, Arc<CableTypeRow>>,
    panel_lanes: BTreeMap<TermKey, Vec<(LocalPin, LocalPin)>>,
    terminal_bits: BTreeMap<TermKey, Vec<TerminalBit>>,
    paths: BTreeMap<TermKey, PathsOf>,
    below: BTreeMap<TermKey, (bool, bool)>,
}

impl<'a> SavedPaths<'a> {
    /// Resolve the installed lane transitions and the device boundaries once per definition.
    fn prepare(
        stored: &'a StoredModel,
        order: &[TermKey],
        allow_mapped: bool,
    ) -> Result<Option<Self>> {
        let model = &stored.model;
        let mut wires = Self {
            model: ModelSource::new(model, model),
            types: BTreeMap::new(),
            panel_lanes: BTreeMap::new(),
            terminal_bits: BTreeMap::new(),
            paths: BTreeMap::new(),
            below: BTreeMap::from([(model.root, (false, true))]),
        };
        for (key, row) in &model.rows {
            if key.table != Table::CableTypes {
                continue;
            }
            let row: CableTypeRow = serde_json::from_value(row.clone())?;
            if (row.harness.is_some() || row.binary_map.is_some()) && !allow_mapped {
                return Ok(None);
            }
            if row.harness.is_none() {
                let [a, b] = row.ends.as_slice() else {
                    return Ok(None);
                };
                if a.pins.len() != b.pins.len()
                    || a.pins.is_empty()
                    || row.lane_map.len() != a.pins.len()
                    || !row
                        .lane_map
                        .iter()
                        .copied()
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .eq(0..b.pins.len())
                {
                    return Ok(None);
                }
            }
            if wires.types.insert(key.term, Arc::new(row)).is_some() {
                return Ok(None);
            }
        }

        for &term in order.iter().rev() {
            let kind = wires.model.kind(term)?;
            if kind == Some(ComponentKind::Panel) {
                let mut pins = wires.model.pins_binding_to(term, "")?;
                pins.sort_unstable();
                let mut lanes = Vec::new();
                for &pin in &pins {
                    if let Some(partner) = wires.model.panel_across(term, pin)? {
                        if partner == pin
                            || pins.binary_search(&partner).is_err()
                            || wires.model.panel_across(term, partner)? != Some(pin)
                        {
                            return Ok(None);
                        }
                        if pin < partner {
                            lanes.push((pin, partner));
                        }
                    }
                }
                wires.panel_lanes.insert(term, lanes);
            }
            let is_device = kind.is_some_and(ComponentKind::is_device);
            if is_device && !wires.model.exports(term)?.is_empty() {
                wires
                    .terminal_bits
                    .insert(term, own_terminal_bits(stored, &wires.model, term)?);
            }
            let (some_below, some_free) = wires.below.get(&term).copied().unwrap_or_default();
            for cell in model.cells_of(term) {
                let desc = wires.below.entry(cell.child).or_default();
                desc.0 |= is_device || some_below;
                desc.1 |= !is_device && some_free;
            }
        }

        Ok(Some(wires))
    }
}

impl PathInputs for SavedPaths<'_> {
    fn wires(&self) -> &dyn WireSource {
        &self.model
    }

    fn child_paths(&self, term: TermKey) -> Result<Held<'_, PathsOf>> {
        Ok(Held::Borrowed(
            self.paths.get(&term).context("missing child path fold")?,
        ))
    }

    fn own_bits(&self, term: TermKey) -> Result<Vec<TerminalBit>> {
        Ok(self.terminal_bits.get(&term).cloned().unwrap_or_default())
    }

    fn lanes(
        &self,
        owner: TermKey,
        cell: LocalCell,
        cable: bool,
        visit: &mut dyn FnMut(LocalPin, LocalPin),
    ) -> Result<()> {
        let term = self.model.child(owner, cell);
        if cable {
            let ty = self.types.get(&term).context("missing cable lane map")?;
            if ty.harness.is_some() {
                let mut dark = Vec::new();
                for branch in &ty.ends[1..] {
                    let branch_pins: Vec<LocalPin> =
                        branch.pins.iter().copied().map(LocalPin).collect();
                    if crate::build::wiring::harness_branch_is_dark(
                        &self.model,
                        owner,
                        &[cell],
                        &branch_pins,
                    )? {
                        dark.extend_from_slice(&branch.pins);
                    }
                }
                for &pin in &ty.ends[0].pins {
                    let pin = LocalPin(pin);
                    if let Some(partner) = self.model.cable_partner(term, pin)? {
                        if !dark.contains(&partner.0) {
                            visit(pin, partner);
                        }
                    }
                }
            } else {
                for (i, &j) in ty.lane_map.iter().enumerate() {
                    visit(LocalPin(ty.ends[0].pins[i]), LocalPin(ty.ends[1].pins[j]));
                }
            }
        } else {
            for &(a, b) in self
                .panel_lanes
                .get(&term)
                .context("missing panel lane map")?
            {
                visit(a, b);
            }
        }
        Ok(())
    }

    fn cable_type(&self, term: TermKey) -> Result<Option<Arc<CableTypeRow>>> {
        Ok(self.types.get(&term).cloned())
    }
}

fn own_terminal_bits(
    stored: &StoredModel,
    wires: &ModelSource<'_>,
    term: TermKey,
) -> Result<Vec<TerminalBit>> {
    let bindings = &stored.bindings;
    let mut lookup = term;
    while !bindings.terms.contains_key(&lookup) {
        let Some(base) = stored.model.terms.get(&lookup).and_then(|t| t.variant_of) else {
            break;
        };
        lookup = base;
    }
    let id = bindings
        .terms
        .get(&lookup)
        .context("missing exported device specification")?;
    let bound = crate::verilog_persistence::bound_from_tables(
        &bindings.specifications,
        &bindings.bindings,
        id,
    )?;
    let specification = &bound.specification;
    let positions: BTreeMap<_, _> = specification
        .terminals
        .iter()
        .enumerate()
        .map(|(pin, terminal)| (terminal.id.as_str(), pin as u32))
        .collect();
    let pools = crate::verilog_constraints::default_pool_selection(specification)?;
    let pins = wires.pins(term)?;
    let mut bits = Vec::new();
    for stub in &pins.stubs {
        let Some(interface) = specification.interfaces.get(&stub.port) else {
            continue;
        };
        let terminals = match &interface.binding {
            TerminalBinding::Fixed { terminals } => terminals,
            TerminalBinding::Pool { .. } => {
                pools.get(&stub.port).context("missing pooled terminals")?
            }
            TerminalBinding::Template { .. } => continue,
        };
        let start = usize::try_from(stub.offset)?;
        let end = usize::try_from(
            stub.offset
                .checked_add(stub.len)
                .context("terminal range overflow")?,
        )?;
        for (index, terminal) in terminals
            .get(start..end)
            .context("terminal stub outside its interface")?
            .iter()
            .enumerate()
        {
            let pin = positions
                .get(terminal.as_str())
                .context("missing fixed terminal")?;
            bits.push((stub.net.0, stub.net_offset + index as u64, *pin));
        }
    }
    Ok(bits)
}

fn held_classes(
    links: &[crate::term_graph::PackedRows<'_>],
    closed: &[crate::term_graph::PackedRows<'_>],
    types: &BTreeMap<TermKey, Arc<CableTypeRow>>,
) -> Result<ClosedPathClasses> {
    let mut signatures = BTreeMap::new();
    for row in links.iter().flat_map(|rows| rows.iter()) {
        let (a, b, steps): (u32, u32, Vec<(bool, u32)>) = serde_json::from_str(row.text("shape")?)?;
        for (rank, pins, width) in row.link_items()? {
            ensure!(
                pins.len() == 2 + steps.len() * 2,
                "invalid closed path signature shape"
            );
            let signature = FlatLink {
                a: (TermKey(a), u32::try_from(pins[0])?),
                b: (TermKey(b), u32::try_from(pins[pins.len() - 1])?),
                steps: steps
                    .iter()
                    .zip(pins[1..].chunks_exact(2))
                    .map(|(&(cable, term), pins)| {
                        Ok(StepSig {
                            cable,
                            ty: TermKey(term),
                            pin_in: u32::try_from(pins[0])?,
                            pin_out: u32::try_from(pins[1])?,
                        })
                    })
                    .collect::<Result<_>>()?,
            };
            let expected = signature
                .steps
                .iter()
                .find(|step| step.cable)
                .map(|step| types.get(&step.ty).context("untyped cable step"))
                .transpose()?
                .map_or(1, |ty| crate::build::skeleton::cable_strands(ty));
            ensure!(
                i64::from(expected) == width,
                "incorrect width for closed path class {rank}"
            );
            ensure!(
                signatures.insert(rank, signature).is_none(),
                "duplicate closed path class {rank}"
            );
        }
    }
    let mut held = ClosedPathClasses::new();
    let mut used = BTreeSet::new();
    for row in closed.iter().flat_map(|rows| rows.iter()) {
        for (term, rank, count) in row.closed_items()? {
            ensure!(count > 0, "invalid closed path class count");
            let signature = signatures
                .get(&rank)
                .context("closed path count names an unknown class")?;
            used.insert(rank);
            ensure!(
                held.entry(TermKey(u32::try_from(term)?))
                    .or_default()
                    .insert(signature.clone(), u64::try_from(count)?)
                    .is_none(),
                "duplicate closed path signature in term {term}"
            );
        }
    }
    ensure!(
        used.len() == signatures.len(),
        "stored closed path classes include an unused class"
    );
    Ok(held)
}
