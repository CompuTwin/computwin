//! P1 over resolved term power points and their electrically enclosing placement contexts.
mod exported;

use super::{
    board::Parents,
    internal::{LocalNet, LocalPin},
    power::{boundary_leaves, placed_power_part, PartSource},
    root_checks::PlacementNames,
    routes::{placed_cable_routes, ModelSource},
    wiring::{net_ends, render_chain, terms_along, Pinned, Structure, WireSource},
    BuildCx, LocalCell,
};
use anyhow::{ensure, Context, Result};
use fabric_model::{
    conductors::{PowerPart, TerminalRef},
    normalized::{Model, Table, TermKey},
};
use fabric_validate::{
    conductor_checks::{
        mating_report, power_budget_report, power_terminal_report, MatingReport, PowerBudgetReport,
        PowerTerminalReport, PowerTopology,
    },
    CheckResult,
};
use fabric_verilog::specification::ComponentKind;
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

struct PowerView<'a> {
    model: &'a Model,
    source: ModelSource<'a>,
    boundary: BTreeSet<(String, String)>,
    locate: &'a dyn Fn(&str) -> Result<Option<super::ids::Chain>>,
    without_conductors: bool,
}

impl PowerView<'_> {
    fn placement(&self, path: &str) -> Result<(TermKey, Vec<LocalCell>)> {
        let chain = (self.locate)(path)?
            .with_context(|| format!("the power network has no part {path}"))?;
        let &(parent, cell) = chain
            .last()
            .context("the top has no power part placement")?;
        Ok((
            self.source.child(parent, cell),
            chain.into_iter().map(|(_, cell)| cell).collect(),
        ))
    }

    fn facts(&self, term: TermKey, placement: &[LocalCell], path: &str) -> Result<PowerPart> {
        let effective = self.model.variant_term_at(path).unwrap_or(term);
        let mut facts = self.source.power_part(effective)?;
        if facts.is_none() && effective != term {
            facts = self.source.power_part(term)?;
        }
        let facts = facts.with_context(|| format!("the power network has no part {path}"))?;
        placed_power_part(&self.source, term, placement, &facts, Some(&self.boundary))
            .map(|(_, facts)| facts)
    }

    fn conductor_ends(&self, leaf: &TerminalRef) -> Result<Vec<TerminalRef>> {
        let root = self.source.root();
        let (term, chain) = self.placement(&leaf.part)?;
        let pin = (0..self.source.terminal_count(term)?)
            .map(|i| LocalPin(i as u32))
            .find_map(|pin| match self.source.terminal_id(term, pin) {
                Ok(id) if id == leaf.terminal => Some(Ok(pin)),
                Err(error) => Some(Err(error)),
                _ => None,
            })
            .transpose()?
            .with_context(|| format!("the power network has no terminal {}", leaf.path()))?;
        let mut wired = Vec::new();
        for end in net_ends(&self.source, root, &Pinned { chain, pin })?
            .into_iter()
            .flatten()
        {
            let at = *terms_along(&self.source, root, &end.leaf.chain)
                .last()
                .context("a net end has no term")?;
            if !self
                .source
                .power_part(at)?
                .is_some_and(|part| part.conductor)
            {
                continue;
            }
            let path = render_chain(&self.source, root, &end.leaf.chain);
            let terminal = self.source.terminal_id(at, end.leaf.pin)?;
            let facts = self.facts(at, &end.leaf.chain, &path)?;
            if facts
                .terminals
                .get(&terminal)
                .and_then(|pin| pin.meets.as_ref())
                == Some(leaf)
            {
                wired.push(TerminalRef::new(path, terminal));
            }
        }
        wired.sort();
        wired.dedup();
        Ok(wired)
    }
}

impl PowerTopology for PowerView<'_> {
    type Part = Arc<PowerPart>;

    fn power_part(&self, path: &str) -> Result<Self::Part, String> {
        let read = || {
            let (term, placement) = self.placement(path)?;
            self.facts(term, &placement, path).map(Arc::new)
        };
        read().map_err(|error: anyhow::Error| format!("{error:#}"))
    }

    fn conductors_on(&self, leaf: &TerminalRef) -> Result<Vec<TerminalRef>, String> {
        if self.without_conductors {
            return Ok(Vec::new());
        }
        self.conductor_ends(leaf)
            .map_err(|error| format!("{error:#}"))
    }
    fn exporters_of(&self, leaf: &TerminalRef) -> Result<Vec<TerminalRef>, String> {
        let collect = || -> Result<Vec<TerminalRef>> {
            let root = self.source.root();
            let (_, chain) = self.placement(&leaf.part)?;
            let terms = terms_along(&self.source, root, &chain);
            let mut wrappers = Vec::new();
            for depth in 1..chain.len() {
                let term = terms[depth];
                if self.source.power_part(term)?.is_none() {
                    continue;
                }
                let wrapper = &chain[..depth];
                let path = render_chain(&self.source, root, wrapper);
                let facts = self.facts(term, wrapper, &path)?;
                for (id, pin) in &facts.terminals {
                    let mut target = pin.exports.clone();
                    while let Some(at) = target {
                        if &at == leaf {
                            wrappers.push(TerminalRef::new(&path, id));
                            break;
                        }
                        if !leaf
                            .part
                            .strip_prefix(&at.part)
                            .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
                        {
                            break;
                        }
                        target = self
                            .power_terminal(&at)
                            .map_err(anyhow::Error::msg)?
                            .exports;
                    }
                }
            }
            wrappers.sort_unstable();
            Ok(wrappers)
        };
        collect().map_err(|error| format!("{error:#}"))
    }
}

/// A scope has the same electrical graph wherever it is placed when none of its nets continue
/// above its parent edge. Otherwise all of the parent is part of the context, including nets that
/// a converter's *other* port can take farther up. Looking at just the subject's own net would
/// treat those converter outputs as equivalent when they are not.
struct PlacementContexts<'a> {
    source: &'a ModelSource<'a>,
    parents: Parents,
    occurrences: HashMap<TermKey, u128>,
    placement_sensitive: bool,
}

impl PlacementContexts<'_> {
    fn count(&mut self, term: TermKey) -> Result<u128> {
        if term == self.source.root() {
            return Ok(1);
        }
        if let Some(&known) = self.occurrences.get(&term) {
            return Ok(known);
        }
        let parents = self
            .parents
            .edges_of(term)
            .map(|(parent, _)| parent)
            .collect::<Vec<_>>();
        let mut total = 0u128;
        for parent in parents {
            total = total
                .checked_add(self.count(parent)?)
                .context("power placement count overflow")?;
        }
        self.occurrences.insert(term, total);
        Ok(total)
    }

    /// The common anchor of a group is variable; the suffix from there to the subject is fixed.
    fn scopes(
        &self,
        owner: TermKey,
        suffix: &[LocalCell],
        out: &mut Vec<(TermKey, Vec<LocalCell>)>,
    ) -> Result<()> {
        if owner == self.source.root() {
            out.push((owner, suffix.to_vec()));
            return Ok(());
        }
        for (parent, cell) in self.parents.edges_of(owner) {
            let mut below = Vec::with_capacity(suffix.len() + 1);
            below.push(cell);
            below.extend_from_slice(suffix);
            let pins = self.source.pins(parent)?;
            if self.placement_sensitive
                || pins.up_runs.iter().any(|wire| wire.cell == cell)
                || self
                    .source
                    .power_part(owner)?
                    .is_some_and(|part| !part.terminals.is_empty())
            {
                self.scopes(parent, &below, out)?;
            } else {
                out.push((parent, below));
            }
        }
        Ok(())
    }

    fn contact_scopes(
        &self,
        owner: TermKey,
        suffix: &[LocalCell],
        live: &[(LocalNet, u64)],
        out: &mut Vec<(TermKey, Vec<LocalCell>)>,
    ) -> Result<()> {
        if owner == self.source.root() || (live.is_empty() && !self.placement_sensitive) {
            out.push((owner, suffix.to_vec()));
            return Ok(());
        }
        for (parent, cell) in self.parents.edges_of(owner) {
            let pins = self.source.pins(parent)?;
            let above = live
                .iter()
                .filter_map(|&(net, bit)| pins.net_above(cell, net, bit))
                .collect::<Vec<_>>();
            let mut below = vec![cell];
            below.extend_from_slice(suffix);
            self.contact_scopes(parent, &below, &above, out)?;
        }
        Ok(())
    }

    fn paths(
        &self,
        anchor: TermKey,
        suffix: &[LocalCell],
        apply: &mut impl FnMut(&[LocalCell]) -> Result<()>,
    ) -> Result<()> {
        if anchor == self.source.root() {
            return apply(suffix);
        }
        for (parent, cell) in self.parents.edges_of(anchor) {
            let mut below = vec![cell];
            below.extend_from_slice(suffix);
            self.paths(parent, &below, apply)?;
        }
        Ok(())
    }
}

/// Check the folded P1 points. Passing contexts contribute counts. Only a diagnostic naming
/// equivalent physical points requires their concrete paths.
pub fn checks(cx: &BuildCx<'_>, model: &Model) -> Result<Vec<CheckResult>> {
    Ok(fold_power_checks(cx, model, PowerReplay::Source, |path| {
        super::root_checks::find_chain(cx, path)
    })?
    .expect("source validation can name power findings"))
}

/// Prove that the saved power inventory contains no conductor that a bridge
/// report could interpret as a cord, bus bar, or rail. Bound types and their
/// placed declarations must agree even when an old archive omits a power row.
pub fn saved_power_conductors_absent(stored: &crate::model_store::StoredModel) -> Result<bool> {
    saved_power_absent(stored, |part| part.conductor)
}

/// Verify that neither a placed specification nor a saved row supplies power-check inputs.
pub fn saved_power_parts_absent(stored: &crate::model_store::StoredModel) -> Result<bool> {
    saved_power_absent(stored, |_| true)
}

fn saved_power_absent(
    stored: &crate::model_store::StoredModel,
    selects: impl Fn(&PowerPart) -> bool,
) -> Result<bool> {
    let model = &stored.model;
    let bindings = &stored.bindings;
    if model.present.contains(&Table::PowerNetwork)
        || !model.placement_overrides.is_empty()
        || !rack_unit_contexts_preserve_wiring(model)
        || model
            .rows
            .keys()
            .any(|key| key.table == Table::PowerNetwork)
    {
        return Ok(false);
    }
    for cell in model.cells.values().flatten() {
        let declared = cell.specification.as_deref();
        let bound = bindings
            .terms
            .get(&cell.child)
            .and_then(|id| bindings.bindings.get(id))
            .and_then(|binding| binding["specification_id"].as_str());
        if declared != bound {
            return Ok(false);
        }
    }
    let ids = bindings.terms.values().collect::<BTreeSet<_>>();
    for id in ids {
        let bound = crate::verilog_persistence::bound_from_tables(
            &bindings.specifications,
            &bindings.bindings,
            id,
        )?;
        if crate::verilog_power_flow::power_part("", &bound)?
            .as_ref()
            .is_some_and(&selects)
        {
            return Ok(false);
        }
    }
    for (key, row) in &model.rows {
        if key.table == Table::PowerParts
            && selects(&serde_json::from_value::<PowerPart>(row.clone())?)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Recompute P1–P3 where every power subject is an invariant export or
/// exposed terminal of an independently bound internal owner.
pub fn saved_export_power_checks(
    stored: &crate::model_store::StoredModel,
) -> Result<Option<Vec<CheckResult>>> {
    exported::checks(stored)
}

/// Replay P2 and P3 from the sealed electrical terms.
pub fn saved_power_terminal_checks(
    stored: &crate::model_store::StoredModel,
) -> Result<Option<Vec<CheckResult>>> {
    use fabric_validate::conductor_checks::{
        POWER_LINK_COMPATIBILITY_CHECK, POWER_LOAD_SOURCED_CHECK,
    };
    if let Some(checks) = saved_invariant_power_terminal_checks(stored)? {
        return Ok(Some(checks));
    }
    Ok(saved_export_power_checks(stored)?.map(|mut checks| {
        checks.retain(|check| {
            [
                POWER_LINK_COMPATIBILITY_CHECK.name(),
                POWER_LOAD_SOURCED_CHECK.name(),
            ]
            .contains(&check.check_name())
        });
        checks
    }))
}

/// Hold invariant conductor inputs without listing repeated failing placements.
fn saved_invariant_power_terminal_checks(
    stored: &crate::model_store::StoredModel,
) -> Result<Option<Vec<CheckResult>>> {
    let model = &stored.model;
    if !model.rows.keys().any(|row| row.table == Table::PowerParts)
        || conductor_variant_terms(model).is_none()
    {
        return Ok(None);
    }
    let names = PlacementNames::new(model);
    fold_power_checks(model, model, PowerReplay::SavedTerminals, |path| {
        names.find(path)
    })
}

/// Replay downstream budgets from complete saved wire and power rows.
pub fn saved_downstream_power_checks(
    stored: &crate::model_store::StoredModel,
) -> Result<Option<Vec<CheckResult>>> {
    if let Some(checks) = saved_invariant_downstream_power_checks(stored)? {
        return Ok(Some(checks));
    }
    Ok(saved_export_power_checks(stored)?.map(|mut checks| {
        checks.retain(|check| {
            check.check_name()
                == fabric_validate::conductor_checks::DOWNSTREAM_POWER_BUDGET_CHECK.name()
        });
        checks
    }))
}

/// Assess each repeated subject in an electrically closed context, including
/// other ports of any downstream converter that can carry current farther.
fn saved_invariant_downstream_power_checks(
    stored: &crate::model_store::StoredModel,
) -> Result<Option<Vec<CheckResult>>> {
    let model = &stored.model;
    if conductor_variant_terms(model).is_none()
        || !model.rows.keys().any(|key| key.table == Table::PowerParts)
        || model.cells_of(model.root).is_empty()
    {
        return Ok(None);
    }
    let source = ModelSource::new(model, model);
    let parents = Parents::of(&source);
    let mut wrappers = BTreeSet::new();
    let mut closed_boundaries = BTreeSet::new();
    for &term in parents.terms() {
        let cells = model.cells_of(term);
        let binding = stored.bindings.terms.get(&term);
        match (term == model.root, model.rows_of(term, Table::Nets).count()) {
            (true, 0) | (false, 1) => {}
            (false, 0) if binding.is_none() && !cells.is_empty() => {
                wrappers.insert(term);
            }
            _ => return Ok(None),
        }
        if cells.iter().any(|cell| {
            cell.specification.is_some() != stored.bindings.terms.contains_key(&cell.child)
        }) {
            return Ok(None);
        }
        let expected = if let Some(id) = binding {
            let bound = crate::verilog_persistence::bound_from_tables(
                &stored.bindings.specifications,
                &stored.bindings.bindings,
                id,
            )?;
            if bound.specification.terminals.is_empty()
                && source.pins(term)?.stubs.is_empty()
                && source.exports(term)?.is_empty()
            {
                closed_boundaries.insert(term);
            }
            let expected = crate::verilog_power_flow::power_part("", &bound)?;
            if let Some(part) = &expected {
                for (pin, terminal) in bound.specification.terminals.iter().enumerate() {
                    if part.terminals.contains_key(&terminal.id)
                        && source.terminal_id(term, LocalPin(u32::try_from(pin)?))? != terminal.id
                    {
                        return Ok(None);
                    }
                }
            }
            expected
        } else {
            None
        };
        let mut rows = model.rows_of(term, Table::PowerParts);
        let actual: Option<PowerPart> = rows
            .next()
            .map(|(_, row)| serde_json::from_value(row.clone()))
            .transpose()?;
        if actual != expected || rows.next().is_some() || (term == model.root && actual.is_some()) {
            return Ok(None);
        }
    }
    // A wrapper has no device of its own. Its omitted wire rows cannot
    // connect closed children, even across several levels of unbound hierarchy.
    for &wrapper in &wrappers {
        if model
            .cells_of(wrapper)
            .iter()
            .any(|cell| !wrappers.contains(&cell.child) && !closed_boundaries.contains(&cell.child))
        {
            return Ok(None);
        }
    }
    let names = PlacementNames::new(model);
    let Some(mut checks) = fold_power_checks(model, model, PowerReplay::SavedBudget, |path| {
        names.find(path)
    })?
    else {
        return Ok(None);
    };
    checks.retain(|check| {
        check.check_name()
            == fabric_validate::conductor_checks::DOWNSTREAM_POWER_BUDGET_CHECK.name()
    });
    Ok(Some(checks))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PowerReplay {
    Source,
    SavedTerminals,
    SavedBudget,
}

fn fold_power_checks(
    structure: &dyn Structure,
    model: &Model,
    replay: PowerReplay,
    locate: impl Fn(&str) -> Result<Option<super::ids::Chain>>,
) -> Result<Option<Vec<CheckResult>>> {
    if !model.rows.keys().any(|row| row.table == Table::PowerParts) {
        return Ok(Some(Vec::new()));
    }
    let source_backed = replay == PowerReplay::Source;
    let assess_budget = replay != PowerReplay::SavedTerminals;
    let source = ModelSource::new(model, structure);
    let boundary = boundary_leaves(&source)?;
    let view = PowerView {
        model,
        source,
        boundary,
        locate: &locate,
        without_conductors: false,
    };
    let root = view.source.root();
    let mut variant_power_facts = false;
    for (&term, variant) in &model.terms {
        if let Some(base) = variant.variant_of {
            let altered = view.source.power_part(term)?;
            variant_power_facts |= altered.is_some() && altered != view.source.power_part(base)?;
        }
    }
    let mut placement_sensitive = variant_power_facts;
    for (part, _) in &view.boundary {
        let (term, _) = view.placement(part)?;
        placement_sensitive |= view.source.power_part(term)?.is_some();
    }
    if placement_sensitive && !source_backed {
        return Ok(None);
    }
    let mut context = PlacementContexts {
        source: &view.source,
        parents: Parents::of(&view.source),
        occurrences: HashMap::new(),
        placement_sensitive,
    };
    let mut subjects = Vec::new();
    for &owner in context.parents.terms() {
        for index in 0..view.source.cell_count(owner) {
            let cell = LocalCell(index as u32);
            let part = view.source.child(owner, cell);
            if view.source.power_part(part)?.is_some() {
                let mut groups = Vec::new();
                context.scopes(owner, &[cell], &mut groups)?;
                for (anchor, suffix) in groups {
                    let mut first = context.parents.first_path(root, anchor);
                    first.extend_from_slice(&suffix);
                    let path = render_chain(&view.source, root, &first);
                    subjects.push((path, anchor, suffix, first, part));
                }
            }
        }
    }
    subjects.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut checks = PowerBudgetReport::default();
    let mut terminals = PowerTerminalReport::default();
    let mut named = Vec::new();
    let assess = |path: &str,
                  placement: &[LocalCell],
                  term|
     -> Result<(PowerBudgetReport, PowerTerminalReport)> {
        let part = view.facts(term, placement, path)?;
        let budget = if assess_budget {
            power_budget_report(&view, std::iter::once((path, &part)))
                .map_err(anyhow::Error::msg)?
        } else {
            PowerBudgetReport::default()
        };
        Ok((
            budget,
            power_terminal_report(&view, path, &part).map_err(anyhow::Error::msg)?,
        ))
    };
    for (path, anchor, suffix, first, term) in subjects {
        let copies = context.count(anchor)?;
        ensure!(copies > 0, "power context has no placement");
        let sample = assess(&path, &first, term)?;
        if !sample.0.names_subjects() && !sample.1.names_subjects() {
            checks
                .include(sample.0, copies)
                .map_err(anyhow::Error::msg)?;
            terminals
                .include(sample.1, copies)
                .map_err(anyhow::Error::msg)?;
        } else if copies == 1 {
            named.push((path, sample));
        } else if source_backed {
            context.paths(anchor, &suffix, &mut |chain| {
                let path = render_chain(&view.source, root, chain);
                let assessment = assess(&path, chain, term)?;
                named.push((path, assessment));
                Ok(())
            })?;
        } else {
            return Ok(None);
        }
    }
    named.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    for (_, (budget, assessment)) in named {
        checks.include(budget, 1).map_err(anyhow::Error::msg)?;
        terminals
            .include(assessment, 1)
            .map_err(anyhow::Error::msg)?;
    }
    let mut rows = if assess_budget {
        checks.into_checks()
    } else {
        Vec::new()
    };
    rows.extend(terminals.into_checks());
    Ok(Some(rows))
}

/// MK7 depends only on the modeled conductor's physical ends. Stop the context when none of
/// these nets continue upward, even if another net of the enclosing term leaves it.
pub(super) fn mating_checks(cx: &BuildCx<'_>, model: &Model) -> Result<Vec<CheckResult>> {
    let source = ModelSource::new(model, cx);
    let catalog = cx.catalog()?;
    let cable_types = super::root_checks::cable_types(model)?;
    let cable_candidates = if model.rows.keys().any(|key| key.table == Table::PowerParts) {
        cable_types
            .iter()
            .filter(|(_, cable)| cable.harness.is_none())
            .map(|(&term, _)| term)
            .collect()
    } else {
        super::root_checks::cable_mating_types(cx, model, &cable_types)?
    };
    Ok(
        mating_report_from_terms(model, &source, &catalog, &cable_candidates, true)?
            .expect("source validation can name every connector subject")
            .into_checks(),
    )
}

/// The base hierarchy and wire tables are authoritative for these contexts.
/// Returns both variant terms and the base terms whose placement counts were split.
pub fn conductor_variant_terms(model: &Model) -> Option<BTreeSet<TermKey>> {
    conductor_variants_with(model, VariantUse::Conductors)
}

/// Rack assignments and board part placements may differ without changing the wiring.
pub fn wiring_variant_terms(model: &Model) -> Option<BTreeSet<TermKey>> {
    conductor_variants_with(model, VariantUse::Wiring)
}

/// Declaring owners may inherit their entire physical layout across changes
/// in rack metadata. A context-specific terminal or net binding needs its
/// own physical reachability proof.
pub fn reachability_variant_terms_hold(model: &Model) -> bool {
    model.terms.iter().all(|(term, definition)| {
        definition.variant_of.is_some() == model.variant_contexts.contains_key(term)
            && definition.variant_of.is_none_or(|base| {
                model
                    .terms
                    .get(&base)
                    .is_some_and(|term| term.variant_of.is_none())
                    && !super::terminal_ends::has_end_contexts(model, base)
            })
    }) && conductor_variants_with(model, VariantUse::Reachability).is_some()
}

/// The measured path reader can follow inherited switch peers in its exact
/// effective rows. Every other wiring and figure-bearing table still agrees.
pub(super) fn latency_wiring_variants_hold(model: &Model, inherited_cables: bool) -> bool {
    conductor_variants_with(model, VariantUse::MeasuredLatency { inherited_cables }).is_some()
}

pub use super::scoped::rack_units::saved_rack_unit_contexts_hold;

/// These overrides change only the equipment's effective rack unit.
/// Wiring readers can still prove the same typed contacts. Geometry readers
/// must apply the overridden value at the selected placement context.
pub fn rack_unit_contexts_preserve_wiring(model: &Model) -> bool {
    model
        .context_overrides
        .iter()
        .all(|row| rack_unit_override(model, row))
}

fn rack_unit_override(
    model: &Model,
    row: &fabric_model::normalized::ContextOverride<TermKey>,
) -> bool {
    use fabric_model::normalized::{ChangeKind, RowKey};
    row.table == Table::DeviceRackPlacements
        && row.pointer == "/start_u"
        && row.kind == ChangeKind::RackU
        && row.value.as_u64().is_some_and(|value| value > 0)
        && model
            .contexts
            .terms
            .get(row.term.0 as usize)
            .and_then(|contexts| contexts.get(row.context as usize))
            .is_some()
        && model
            .rows
            .get(&RowKey {
                term: row.term,
                table: row.table,
                key: row.key.clone(),
            })
            .and_then(|row| row["start_u"].as_u64())
            .is_some_and(|value| value > 0)
}

/// Located cables use their terminal positions and rack geometry. Board-local
/// part positions are a separate field of the internal topology.
pub(crate) fn located_cable_variant_terms(model: &Model) -> Option<BTreeSet<TermKey>> {
    conductor_variants_with(model, VariantUse::LocatedCables)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VariantUse {
    Conductors,
    Wiring,
    Reachability,
    LocatedCables,
    MeasuredLatency { inherited_cables: bool },
}

fn conductor_variants_with(model: &Model, usage: VariantUse) -> Option<BTreeSet<TermKey>> {
    if model
        .context_overrides
        .iter()
        .any(|row| row.table != Table::ReferenceDesignators && !rack_unit_override(model, row))
        || model
            .placement_overrides
            .iter()
            .any(|row| row.table != Table::ReferenceDesignators)
    {
        return None;
    }
    let mut variants = BTreeSet::new();
    for (&term, variant) in &model.terms {
        let Some(base) = variant.variant_of else {
            continue;
        };
        if model.cells.contains_key(&term) {
            return None;
        }
        for &table in Table::ALL {
            let base_rows = model.rows_of(base, table);
            let variant_rows = model.rows_of(term, table);
            let same = match table {
                Table::ReferenceDesignators => true,
                Table::DeviceRackPlacements
                    if matches!(
                        usage,
                        VariantUse::Wiring
                            | VariantUse::Reachability
                            | VariantUse::MeasuredLatency { .. }
                    ) =>
                {
                    true
                }
                // The effective owner inherits the named domain declaration
                // from its base. Membership boxes remain relative to that owner.
                Table::DomainDecls
                    if matches!(
                        usage,
                        VariantUse::Reachability | VariantUse::MeasuredLatency { .. }
                    ) =>
                {
                    let mut variant_rows = variant_rows.peekable();
                    variant_rows.peek().is_none() || base_rows.eq(variant_rows)
                }
                Table::TopoInstances
                    if matches!(usage, VariantUse::MeasuredLatency { .. })
                        && super::terminal_ends::changed_switch_base(model, term).is_some() =>
                {
                    true
                }
                Table::TopoInstances if usage != VariantUse::Conductors => {
                    let mut base_rows = base_rows;
                    let mut variant_rows = variant_rows;
                    variant_rows.all(|(key, row)| {
                        base_rows.next().is_some_and(|(base_key, base)| {
                            base_key == key && same_topology_wiring(base, row)
                        })
                    }) && base_rows.next().is_none()
                }
                // These wire tables are stored on the base term. An alternate
                // row would require reading contacts in that effective context.
                Table::Nets | Table::Faces | Table::PassiveMaps | Table::PowerParts => {
                    variant_rows.count() == 0
                }
                // Ordered physical cohorts read the actual route and each operating cable.
                // An empty variant table inherits the base cable definitions verbatim.
                Table::CableTypes | Table::Cables
                    if matches!(
                        usage,
                        VariantUse::Reachability
                            | VariantUse::MeasuredLatency {
                                inherited_cables: true
                            }
                    ) =>
                {
                    variant_rows.count() == 0
                }
                // The closed cable count uses the declaring term's weight.
                Table::CableTypes | Table::Cables => {
                    base_rows.count() == 0 && variant_rows.count() == 0
                }
                _ => base_rows.eq(variant_rows),
            };
            if !same {
                return None;
            }
        }
        variants.extend([base, term]);
    }
    Some(variants)
}

fn same_topology_wiring(base: &serde_json::Value, variant: &serde_json::Value) -> bool {
    use fabric_model::internal_topology::InternalTopologyInstance;

    if base == variant {
        return true;
    }
    let topology = |row: &serde_json::Value| {
        let mut instance: InternalTopologyInstance = serde_json::from_value(row.clone()).ok()?;
        for component in &mut instance.topology.components {
            component.placement = None;
        }
        Some(instance)
    };
    topology(base).is_some_and(|base| topology(variant) == Some(base))
}

/// Replay the modeled connector contacts of a sealed design. The closed runs must
/// account for every plain cable placement before they can stand for the source
/// build's routed cable population.
pub fn saved_mating_checks(
    stored: &crate::model_store::StoredModel,
) -> Result<Option<Vec<CheckResult>>> {
    if !stored.model.root_facts.contains_key("authored_connectors") {
        return Ok(None);
    }
    saved_routed_mating_checks(stored)
}

/// Replay mating over complete saved routes. A model without authored
/// extensions uses the built-in connector catalog.
pub fn saved_routed_mating_checks(
    stored: &crate::model_store::StoredModel,
) -> Result<Option<Vec<CheckResult>>> {
    let model = &stored.model;
    let cable_types = super::root_checks::cable_types(model)?;
    if cable_types.values().any(|ty| ty.harness.is_some()) {
        return Ok(None);
    }
    let invariant = wiring_variant_terms(model);
    let inherited = invariant.is_none();
    let Some(variants) = (match invariant {
        Some(variants) => Some(variants),
        None => saved_inherited_mating_variants(stored, &cable_types)?,
    }) else {
        return Ok(None);
    };
    let copies = |term| model.placement_counts.get(&term).copied().unwrap_or(0);
    let physical = model
        .rows
        .keys()
        .filter(|key| key.table == Table::Cables)
        .try_fold(0u128, |count, row| count.checked_add(copies(row.term)))
        .context("physical cable count overflow")?;
    let mut closed = 0u128;
    for row in stored.graph.packed("tg_name").iter() {
        if row.text("kind")? != "link" {
            continue;
        }
        let term = TermKey(u32::try_from(row.int("term")?)?);
        if variants.contains(&term) {
            return Ok(None);
        }
        let count = row
            .name_count()?
            .checked_mul(copies(term))
            .context("closed cable count overflow")?;
        closed = closed
            .checked_add(count)
            .context("closed cable count overflow")?;
    }
    if closed != physical {
        return Ok(None);
    }
    let mut fabric = fabric_model::FabricDef::default();
    if let Some(connectors) = model.root_facts.get("authored_connectors") {
        fabric.authored_connectors = serde_json::from_value(connectors.clone())?;
    }
    let catalog = fabric
        .checked_connector_catalog()
        .map_err(anyhow::Error::msg)?;
    if inherited {
        for (&term, cable) in &cable_types {
            if !crate::term_graph::direct_lengths::mapped_type_holds(stored, term, cable, &catalog)?
            {
                return Ok(None);
            }
        }
    }
    let candidates = cable_types.keys().copied().collect();
    saved_cable_mating_checks(model, &catalog, &candidates)
}

/// Only the external faces of the held effective switch routes matter to
/// direct cable mating. A changed internal link without a declared connector
/// adds no mating subject. The caller also holds every cable type and the
/// independent closed run census.
fn saved_inherited_mating_variants(
    stored: &crate::model_store::StoredModel,
    cable_types: &std::collections::BTreeMap<TermKey, Arc<crate::build::routes::CableTypeRow>>,
) -> Result<Option<BTreeSet<TermKey>>> {
    use crate::term_graph::{
        hold_to_derivation,
        local_graph::{rows_with_logical_incidence, LocalGraphs},
    };

    let model = &stored.model;
    if cable_types.is_empty()
        || !model.root_facts.contains_key("authored_connectors")
        || model.variant_contexts.is_empty()
        || !model.placement_overrides.is_empty()
        || !rack_unit_contexts_preserve_wiring(model)
        || model.terms.iter().any(|(term, definition)| {
            definition.variant_of.is_some() != model.variant_contexts.contains_key(term)
        })
        || model.rows.keys().any(|key| {
            matches!(
                key.table,
                Table::Panels
                    | Table::PassiveMaps
                    | Table::TopoDeviceForwarding
                    | Table::TopoLogicalLinks
            )
        })
        || cable_types.values().any(|cable| {
            cable.binary_map.is_some()
                || cable.ends.len() != 2
                || cable.ends.iter().any(|end| end.pins.is_empty())
        })
    {
        return Ok(None);
    }
    let mut variants = BTreeSet::new();
    for (&term, definition) in &model.terms {
        if let Some(base) = definition.variant_of {
            variants.extend([term, base]);
        }
    }
    if cable_types.keys().any(|term| variants.contains(term))
        || model
            .rows
            .keys()
            .any(|key| key.table == Table::Cables && variants.contains(&key.term))
    {
        return Ok(None);
    }

    let source = ModelSource::new(model, model);
    for &term in model.terms.keys() {
        if source.kind(term)? == Some(ComponentKind::InternalLink)
            && source.has_internal_contacts(term)?
        {
            return Ok(None);
        }
    }
    let rows = rows_with_logical_incidence(model, &stored.graph)?;
    let mut graph = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
    if !crate::verilog_isolation::saved_inherited_switch_layout_holds(stored, &mut graph)? {
        return Ok(None);
    }
    hold_to_derivation(stored)?;
    Ok(Some(variants))
}

/// Replay the connector subjects of an independently held closed route graph.
/// Assembly legs have their separate connector proof.
pub fn saved_mapped_mating_checks(
    stored: &crate::model_store::StoredModel,
) -> Result<Option<Vec<CheckResult>>> {
    let model = &stored.model;
    let cable_types = super::root_checks::cable_types(model)?;
    let candidates = cable_types
        .iter()
        .filter_map(|(&term, cable)| cable.harness.is_none().then_some(term))
        .collect();
    let mut fabric = fabric_model::FabricDef::default();
    if let Some(connectors) = model.root_facts.get("authored_connectors") {
        fabric.authored_connectors = serde_json::from_value(connectors.clone())?;
    }
    let catalog = fabric
        .checked_connector_catalog()
        .map_err(anyhow::Error::msg)?;
    saved_cable_mating_checks(model, &catalog, &candidates)
}

fn saved_cable_mating_checks(
    model: &Model,
    catalog: &fabric_model::connector_geometry::CheckedConnectorCatalog,
    candidates: &BTreeSet<TermKey>,
) -> Result<Option<Vec<CheckResult>>> {
    let source = ModelSource::new(model, model);
    Ok(
        mating_report_from_terms(model, &source, catalog, candidates, false)?
            .map(MatingReport::into_checks),
    )
}

fn mating_report_from_terms(
    model: &Model,
    source: &ModelSource<'_>,
    catalog: &fabric_model::connector_geometry::CheckedConnectorCatalog,
    cable_candidates: &BTreeSet<TermKey>,
    expand_named: bool,
) -> Result<Option<MatingReport>> {
    let root = source.root();
    let mut placement_sensitive = false;
    // The normal cable row already accounts for placement-dependent pin selections.
    for key in model.rows.keys().filter(|key| key.table == Table::Cables) {
        if model.terms[&key.term].variant_of.is_some() {
            placement_sensitive = true;
            break;
        }
    }
    let mut contexts = PlacementContexts {
        source,
        parents: Parents::of(source),
        occurrences: HashMap::new(),
        placement_sensitive,
    };
    let mut subjects = Vec::new();
    for &owner in contexts.parents.terms() {
        for index in 0..source.cell_count(owner) {
            let cell = LocalCell(index as u32);
            let part = source.child(owner, cell);
            let cable = cable_candidates.contains(&part);
            let internal = source.kind(part)? == Some(ComponentKind::InternalLink);
            if !cable && !internal {
                continue;
            }
            if internal && !source.has_internal_contacts(part)? {
                continue;
            }
            let pins = source.pins(owner)?;
            let live = (0..source.terminal_count(part)?)
                .filter_map(|pin| pins.net_of_pin(cell, LocalPin(pin as u32)))
                .collect::<Vec<_>>();
            let mut groups = Vec::new();
            contexts.contact_scopes(owner, &[cell], &live, &mut groups)?;
            for (anchor, suffix) in groups {
                let mut first = contexts.parents.first_path(root, anchor);
                first.extend_from_slice(&suffix);
                let path = render_chain(source, root, &first);
                subjects.push((path, anchor, suffix, first, cable));
            }
        }
    }
    let assess = |path: &str, chain: &[LocalCell], cable: bool| -> Result<MatingReport> {
        let mut faces = if cable {
            placed_cable_routes(source, chain, path, &BTreeSet::new())?.end_faces
        } else {
            source.internal_end_faces(chain, path, catalog)?
        };
        faces.sort_unstable();
        faces.dedup();
        Ok(mating_report(&faces, catalog.authored()))
    };
    let mut combined = MatingReport::default();
    let mut named = Vec::new();
    for (path, anchor, suffix, first, cable) in subjects {
        let count = contexts.count(anchor)?;
        let report = assess(&path, &first, cable)?;
        if !report.names_subjects() {
            combined
                .include(report, count)
                .map_err(anyhow::Error::msg)?;
        } else if count == 1 {
            named.push((path, report));
        } else if expand_named {
            contexts.paths(anchor, &suffix, &mut |chain| {
                let path = render_chain(source, root, chain);
                let report = assess(&path, chain, cable)?;
                named.push((path, report));
                Ok(())
            })?;
        } else {
            return Ok(None);
        }
    }
    named.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    for (_, report) in named {
        combined.include(report, 1).map_err(anyhow::Error::msg)?;
    }
    Ok(Some(combined))
}
