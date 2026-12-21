//! A declaring term's uniform modes and explicitly addressed root exceptions.
use super::{
    check_realized_in, owned_net_ends, placed_block_constraints, ranked_choices_in_with_failure,
    relative, scoped_assessments, ModeFailureSite, ModeSource,
};
use crate::{
    build::{
        constraints::{resolve_from, term_of},
        ids::Chain,
        internal::{LocalPin, PinsOf},
        least::join,
        parts::Bound,
        placement_runs::{contexts_of, count, min_text_chain, natural_first_chain, split_suffix},
        port_pools::CableChoices,
        wiring::{render_chain, ExportMap, Held, Structure, WireSource},
        BuildCx, LocalCell,
    },
    verilog_constraints::PreferenceAssessment,
};
use anyhow::{ensure, Context, Result};
use fabric_model::{
    normalized::{Model, TermKey},
    path_order::compare_paths,
};
use fabric_verilog::{
    constraints::{ConstraintSet, ObjectKind},
    specification::ComponentKind,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct Addressed {
    pub(crate) term: TermKey,
    pub(crate) chain: Chain,
    pub(crate) clauses: ConstraintSet,
}

/// Nested declarations can be separated only at children with no outbound
/// wiring. Both the producer and the saved reader prove that cut on their
/// actual term definitions.
pub(crate) fn closed_nested_owners(
    source: &impl WireSource,
    owners: &BTreeMap<TermKey, TermKey>,
) -> Result<Option<BTreeSet<TermKey>>> {
    let mut cuts = BTreeSet::new();
    let mut pending: Vec<_> = owners.keys().copied().collect();
    let mut visited: BTreeSet<_> = pending.iter().copied().collect();
    while let Some(parent) = pending.pop() {
        for cell in 0..source.cell_count(parent) {
            let child = source.child(parent, super::LocalCell(cell as u32));
            if owners.contains_key(&child) && cuts.insert(child) {
                if source.kind(child)? == Some(ComponentKind::Cable)
                    || !source.pins(child)?.stubs.is_empty()
                    || !source.exports(child)?.is_empty()
                {
                    return Ok(None);
                }
            }
            if visited.insert(child) {
                pending.push(child);
            }
        }
    }
    Ok(Some(cuts))
}

/// A concrete root exception and a nested declaration may address the same
/// physical route. This proof covers the independently authored templates.
pub(crate) fn independent_nested_constraints(
    root: &ConstraintSet,
    cuts: &BTreeSet<TermKey>,
) -> bool {
    cuts.is_empty()
        || root
            .obligations
            .iter()
            .all(|clause| clause.kind != ObjectKind::Net)
}

/// The owning term's recipe sees a closed, independently declared child as
/// one opaque cell. Wire and physical identity lookups keep the same source.
pub(crate) struct OwnerWires<'a, S> {
    source: &'a S,
    owner: TermKey,
    cuts: &'a BTreeSet<TermKey>,
}

impl<'a, S> OwnerWires<'a, S> {
    pub(crate) fn new(source: &'a S, owner: TermKey, cuts: &'a BTreeSet<TermKey>) -> Self {
        Self {
            source,
            owner,
            cuts,
        }
    }

    fn is_cut(&self, term: TermKey) -> bool {
        term != self.owner && self.cuts.contains(&term)
    }
}

impl<S: ModeSource> Structure for OwnerWires<'_, S> {
    fn root(&self) -> TermKey {
        self.source.root()
    }
    fn child(&self, term: TermKey, cell: LocalCell) -> TermKey {
        self.source.child(term, cell)
    }
    fn render_cell(&self, term: TermKey, cell: LocalCell) -> String {
        self.source.render_cell(term, cell)
    }
    fn cell_count(&self, term: TermKey) -> usize {
        if self.is_cut(term) {
            0
        } else {
            self.source.cell_count(term)
        }
    }
}

impl<S: ModeSource> WireSource for OwnerWires<'_, S> {
    fn pins(&self, term: TermKey) -> Result<Held<'_, PinsOf>> {
        self.source.pins(term)
    }
    fn exports(&self, term: TermKey) -> Result<Held<'_, ExportMap>> {
        self.source.exports(term)
    }
    fn kind(&self, term: TermKey) -> Result<Option<ComponentKind>> {
        self.source.kind(term)
    }
    fn terminal_id(&self, term: TermKey, pin: LocalPin) -> Result<String> {
        self.source.terminal_id(term, pin)
    }
    fn cable_partner(&self, term: TermKey, pin: LocalPin) -> Result<Option<LocalPin>> {
        self.source.cable_partner(term, pin)
    }
    fn panel_across(&self, term: TermKey, pin: LocalPin) -> Result<Option<LocalPin>> {
        self.source.panel_across(term, pin)
    }
}

impl<S: ModeSource> ModeSource for OwnerWires<'_, S> {
    fn definition(&self, term: TermKey) -> &str {
        self.source.definition(term)
    }
    fn holds_chain(&self, chain: &[(TermKey, LocalCell)]) -> bool {
        chain
            .iter()
            .all(|&(term, cell)| !self.is_cut(self.child(term, cell)))
    }
}

pub(crate) type AddressedByOwner = BTreeMap<TermKey, BTreeMap<String, Addressed>>;

pub(crate) fn partition_root(
    source: &impl WireSource,
    root: &ConstraintSet,
    owners: &BTreeMap<TermKey, TermKey>,
    resolves: impl FnMut(&str) -> Result<Option<Chain>>,
) -> Result<Option<AddressedByOwner>> {
    let Some(placed) = addressed(source, root, resolves, |term| owners.contains_key(&term))? else {
        return Ok(None);
    };
    let mut result = AddressedByOwner::new();
    for (name, at) in placed {
        result.entry(owners[&at.term]).or_default().insert(name, at);
    }
    Ok(Some(result))
}

/// Resolve the declaring placement as an actual ancestor of each root net.
fn addressed(
    source: &impl WireSource,
    root: &ConstraintSet,
    mut resolves: impl FnMut(&str) -> Result<Option<Chain>>,
    owns: impl Fn(TermKey) -> bool,
) -> Result<Option<BTreeMap<String, Addressed>>> {
    let mut cases = BTreeMap::new();
    for clause in root
        .obligations
        .iter()
        .filter(|clause| clause.kind == ObjectKind::Net)
    {
        let Some(mut chain) = resolves(&clause.target)? else {
            return Ok(None);
        };
        let Some((depth, term)) = chain
            .iter()
            .enumerate()
            .find_map(|(index, &(parent, cell))| {
                let child = source.child(parent, cell);
                owns(child).then_some((index + 1, child))
            })
        else {
            return Ok(None);
        };
        chain.truncate(depth);
        let cells: Vec<_> = chain.iter().map(|&(_, cell)| cell).collect();
        let prefix = render_chain(source, source.root(), &cells);
        if relative(&prefix, &clause.target).is_err() {
            return Ok(None);
        }
        let entry = cases.entry(prefix).or_insert_with(|| Addressed {
            term,
            chain,
            clauses: ConstraintSet {
                obligations: Vec::new(),
                ..root.clone()
            },
        });
        entry.clauses.obligations.push(clause.clone());
    }
    Ok(Some(cases))
}

pub(crate) struct Case {
    pub(crate) choices: CableChoices,
    clauses: ConstraintSet,
}

pub(crate) struct Repeated {
    pub(crate) default: Option<(u128, Case)>,
    pub(crate) named: BTreeMap<String, Case>,
}

pub(super) enum Decision {
    Selected(Repeated),
    Rejected(Failure),
}

pub(super) struct Failure {
    pub(super) error: anyhow::Error,
    site: Option<ModeFailureSite>,
}

impl Failure {
    /// Two failures can be compared only when both came from an ordered pass.
    pub(super) fn first(self, other: Self) -> Option<Self> {
        let order = self.site.as_ref()?.compare(other.site.as_ref()?);
        Some(if order.is_gt() { other } else { self })
    }
}

pub(super) fn first_lexical_placement(
    cx: &BuildCx<'_>,
    contexts: &[crate::build::placement_runs::Context],
) -> Result<String> {
    let prefix = contexts
        .iter()
        .map(|context| {
            let cells: Vec<_> = min_text_chain(cx, context, '/')
                .into_iter()
                .map(|(_, cell)| cell)
                .collect();
            let mut prefix = render_chain(cx, cx.ids().root(), &cells);
            prefix.push('/');
            prefix
        })
        .min()
        .context("missing first unaddressed passive mode placement")?;
    Ok(prefix.trim_end_matches('/').to_owned())
}

impl Repeated {
    pub(super) fn select(
        cx: &BuildCx<'_>,
        term: TermKey,
        cuts: &BTreeSet<TermKey>,
        root: &ConstraintSet,
        block: &ConstraintSet,
        objectives: &[String],
        addressed: BTreeMap<String, Addressed>,
    ) -> Result<Option<Decision>> {
        let mut remaining = contexts_of(cx, term);
        for case in addressed.values() {
            let mut removed = 0;
            remaining = remaining
                .into_iter()
                .flat_map(|context| {
                    let (picked, rest) = split_suffix(&context, &case.chain);
                    removed += picked.iter().map(|c| count(c)).sum::<u128>();
                    rest
                })
                .collect();
            ensure!(
                removed == 1,
                "named passive mode scope is not one placement"
            );
        }
        let population = remaining.iter().map(|context| count(context)).sum::<u128>();
        ensure!(
            population + addressed.len() as u128 == cx.ids().block(term).placements,
            "passive mode scopes do not partition the declaring term"
        );
        let render = |chain: Chain| {
            let cells: Vec<_> = chain.into_iter().map(|(_, cell)| cell).collect();
            render_chain(cx, cx.ids().root(), &cells)
        };
        let first = remaining
            .iter()
            .map(|context| render(natural_first_chain(cx, context)))
            .min_by(|a, b| compare_paths(a, b));

        let source = OwnerWires::new(cx, term, cuts);
        let solve = |prefix: &str,
                     local_root: &ConstraintSet,
                     count,
                     failure: &mut Option<ModeFailureSite>|
         -> Result<Option<Case>> {
            let Some(clauses) = placed_block_constraints(local_root, block, prefix, count)? else {
                return Ok(None);
            };
            let Some(choices) = ranked_choices_in_with_failure(
                &source,
                term,
                prefix,
                &clauses,
                objectives,
                |name| owned_net_ends(cx, &source, term, name),
                |term| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
                Some(failure),
            )?
            else {
                return Ok(None);
            };
            Ok(Some(Case { clauses, choices }))
        };

        let ordinary = ConstraintSet {
            obligations: Vec::new(),
            ..root.clone()
        };
        let mut failure = None;
        let default = if let Some(first) = first {
            let mut site = None;
            match solve(&first, &ordinary, population, &mut site) {
                Ok(Some(choice)) => Some((population, choice.relative_to(&first)?)),
                Ok(None) => return Ok(None),
                Err(error) => {
                    // The template is uniform. Reproduce a cable failure at the
                    // first spelling the component pass would actually visit.
                    let (error, site) = if matches!(site, Some(ModeFailureSite::Cable(_))) {
                        let lexical = first_lexical_placement(cx, &remaining)?;
                        let prefix = lexical.as_str();
                        if prefix == first {
                            (error, site)
                        } else {
                            let mut site = None;
                            let Err(error) = solve(prefix, &ordinary, population, &mut site) else {
                                return Ok(None);
                            };
                            if !matches!(site, Some(ModeFailureSite::Cable(_))) {
                                return Ok(None);
                            }
                            (error, site)
                        }
                    } else {
                        (error, site)
                    };
                    failure = Some(Failure { error, site });
                    None
                }
            }
        } else {
            None
        };
        let mut named = BTreeMap::new();
        for (prefix, inputs) in addressed {
            let mut site = None;
            match solve(&prefix, &inputs.clauses, 1, &mut site) {
                Ok(Some(choice)) => {
                    named.insert(prefix.clone(), choice.relative_to(&prefix)?);
                }
                Ok(None) => return Ok(None),
                Err(error) => {
                    let mut rejected = Failure { error, site };
                    if let Some(previous) = failure {
                        let Some(first) = previous.first(rejected) else {
                            return Ok(None);
                        };
                        rejected = first;
                    }
                    failure = Some(rejected);
                }
            }
        }
        if let Some(error) = failure {
            return Ok(Some(Decision::Rejected(error)));
        }
        Ok(Some(Decision::Selected(Self { default, named })))
    }

    pub(super) fn ordered_grouped_owners(
        &self,
        cx: &BuildCx<'_>,
        definition: &str,
        proved: &mut BTreeSet<TermKey>,
    ) -> Result<()> {
        if let Some((count, choice)) = &self.default {
            if choice.choices.grouped_paths_checked_in_order {
                let term = cx
                    .ids()
                    .keys()
                    .find(|&term| cx.ids().name(term) == definition)
                    .context("unaddressed passive mode class is missing")?;
                ensure!(
                    cx.ids().block(term).placements == *count,
                    "unaddressed passive mode population differs"
                );
                proved.insert(term);
            }
        }
        let mut named = BTreeMap::<TermKey, u128>::new();
        for (prefix, choice) in &self.named {
            if choice.choices.grouped_paths_checked_in_order {
                let at = resolve_from(cx, cx.ids().root(), prefix)?
                    .filter(|at| at.tail.is_empty())
                    .context("addressed passive mode placement is missing")?;
                *named.entry(term_of(cx.ids(), &at.chain)).or_default() += 1;
            }
        }
        proved.extend(named.into_iter().filter_map(|(term, count)| {
            (cx.ids().block(term).placements == count).then_some(term)
        }));
        Ok(())
    }

    pub(super) fn check_realized(&self, cx: &BuildCx<'_>, definition: &str) -> Result<()> {
        if let Some((count, choice)) = &self.default {
            let term = cx
                .ids()
                .keys()
                .find(|&term| cx.ids().name(term) == definition)
                .context("unaddressed passive mode class is missing")?;
            ensure!(
                cx.ids().block(term).placements == *count,
                "unaddressed passive mode population differs"
            );
            check_realized_in(cx, term, &choice.clauses, &choice.choices)?;
        }
        let mut named = BTreeMap::<TermKey, u128>::new();
        for (prefix, choice) in &self.named {
            let at = resolve_from(cx, cx.ids().root(), prefix)?
                .filter(|at| at.tail.is_empty())
                .context("addressed passive mode placement is missing")?;
            let term = term_of(cx.ids(), &at.chain);
            *named.entry(term).or_default() += 1;
            check_realized_in(cx, term, &choice.clauses, &choice.choices)?;
        }
        ensure!(
            named
                .into_iter()
                .all(|(term, count)| cx.ids().block(term).placements == count),
            "addressed passive mode class also contains an unaddressed placement"
        );
        Ok(())
    }

    pub(super) fn assessments(
        &self,
        model: &Model,
        definition: &str,
    ) -> Result<Vec<PreferenceAssessment>> {
        let mut rows = if let Some((_, choice)) = &self.default {
            let term = super::declaring_term(model, definition)?;
            scoped_assessments(model, term, &choice.choices)?
        } else {
            Vec::new()
        };
        for (prefix, choice) in &self.named {
            append_assessments(&mut rows, prefix, &choice.choices);
        }
        super::sort_assessments(&mut rows);
        Ok(rows)
    }
}

impl Case {
    fn relative_to(mut self, prefix: &str) -> Result<Self> {
        for clause in &mut self.clauses.obligations {
            clause.target = relative(prefix, &clause.target)?.to_owned();
        }
        Ok(self)
    }
}

pub(crate) fn append_assessments(
    rows: &mut Vec<PreferenceAssessment>,
    prefix: &str,
    choices: &CableChoices,
) {
    for assessment in &choices.assessments {
        let mut row = assessment.clone();
        row.target = join(prefix, &row.target);
        row.cable = join(prefix, &row.cable);
        rows.push(row);
    }
}
