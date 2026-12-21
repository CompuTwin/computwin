//! Joint ranking for the named stock product on complete passive paths.
use super::{
    default_route::{
        self,
        grouped_lanes::{self, PhysicalComponent},
    },
    ModeFailureSite, ModeSource,
};
use crate::build::{
    constraints::resolve_from, parts::Bound, port_pools::CableChoices, wiring, BuildCx, LocalCell,
};
use crate::verilog_link_requests::{self, Slot};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::{
    constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass},
    constraints::{ConstraintProperty as P, ConstraintSet, Evaluated, ObjectKind},
    specification::{BoundSpecification, ComponentKind},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(crate) const FACT: &str = "ranked_stock_mode_bindings";

pub(crate) const OBJECTIVE: &str = "RT_PREFERRED_MODE";

mod inventory;
mod optical;
pub(crate) mod selectors;

pub(crate) use optical::LengthAssessment;

#[derive(Clone)]
pub(crate) struct Scope {
    pub(crate) requests: BTreeSet<String>,
    pub(crate) modes: ConstraintSet,
    pub(crate) owners: BTreeMap<String, (TermKey, Vec<LocalCell>)>,
    pub(crate) has_root_net_sets: bool,
    pub(crate) selector_cables: selectors::SelectedWires,
}

impl Scope {
    pub(crate) fn from_root(
        root: &ConstraintSet,
        scoped: bool,
        has_local_modes: bool,
        slots: &[Slot<'_>],
    ) -> Option<Self> {
        Self::from_root_with(root, scoped, has_local_modes, slots, false)
    }

    pub(crate) fn from_root_with(
        root: &ConstraintSet,
        scoped: bool,
        has_local_modes: bool,
        slots: &[Slot<'_>],
        allow_hard_only: bool,
    ) -> Option<Self> {
        if slots.is_empty() || scoped {
            return None;
        }
        let modes = ConstraintSet {
            obligations: root
                .obligations
                .iter()
                .filter(|o| !super::is_orthogonal_non_mode_clause(o.property))
                .cloned()
                .collect(),
            ..root.clone()
        };
        // Exact root membership belongs to the normal domain proof.
        if !super::ranked_root_clauses(&modes)
            || (!has_local_modes
                && !modes.obligations.iter().any(|clause| {
                    clause.property == P::PreferredMode
                        || (allow_hard_only
                            && clause.kind == ObjectKind::Net
                            && super::hard_requirement(clause.property))
                }))
        {
            return None;
        }
        Some(Self {
            requests: slots.iter().map(|slot| slot.target.clone()).collect(),
            modes,
            owners: BTreeMap::new(),
            has_root_net_sets: false,
            selector_cables: BTreeMap::new(),
        })
    }

    pub(crate) fn blocks_admissible<'a>(
        root: TermKey,
        blocks: impl IntoIterator<Item = (TermKey, &'a ConstraintSet)>,
    ) -> bool {
        !blocks.into_iter().any(|(author, block)| {
            author == root
                || block.obligations.iter().any(|clause| {
                    clause.property != P::PreferredMode && !super::hard_requirement(clause.property)
                })
        })
    }

    /// A composed hop failure names the exact cap this stock search left to
    /// the domain checker. It is a decided candidate rejection.
    pub(crate) fn proves_hop_rejection(&self, error: &anyhow::Error) -> bool {
        let Some(rejection) =
            error.downcast_ref::<crate::verilog_constraints::ConstraintRejection>()
        else {
            return false;
        };
        self.modes
            .obligations
            .iter()
            .filter(|clause| clause.kind == ObjectKind::Domain && clause.property == P::MaxHopCount)
            .any(|clause| {
                let id = clause.id();
                rejection
                    .0
                    .diagnostics
                    .iter()
                    .flat_map(|diagnostic| &diagnostic.obligations)
                    .any(|reference| reference.id == id)
            })
    }

    pub(in crate::build) fn check_realized(
        &self,
        cx: &BuildCx<'_>,
        choices: &CableChoices,
    ) -> Result<()> {
        super::check_ranked_root_wires(cx, &self.modes, &self.selector_cables, choices)
    }

    pub(crate) fn single_owner_nets<'a>(
        source: &impl ModeSource,
        declarations: &BTreeMap<TermKey, (u128, &ConstraintSet)>,
        placed: &'a BTreeMap<TermKey, Vec<LocalCell>>,
    ) -> Option<BTreeMap<String, &'a [LocalCell]>> {
        let root = source.root();
        let mut nets = BTreeMap::new();
        for (&term, chain) in placed {
            if chain.is_empty() || wiring::terms_along(source, root, chain).last() != Some(&term) {
                return None;
            }
            let prefix = wiring::render_chain(source, root, chain);
            for clause in &declarations[&term].1.obligations {
                if clause.property == P::PreferredMode || super::hard_requirement(clause.property) {
                    nets.insert(
                        super::super::least::join(&prefix, &clause.target),
                        chain.as_slice(),
                    );
                }
            }
        }
        Some(nets)
    }

    pub(crate) fn place_on_routes(
        mut self,
        source: &impl ModeSource,
        routes: &ClosedRoutes,
        declarations: &BTreeMap<TermKey, (u128, &ConstraintSet)>,
        mut one_placement: impl FnMut(TermKey) -> Result<Option<Vec<LocalCell>>>,
    ) -> Result<Option<Self>> {
        if declarations.is_empty() {
            return Ok(Some(self));
        }
        let root = source.root();
        let mut on_route = BTreeMap::<TermKey, BTreeSet<&[LocalCell]>>::new();
        if declarations.values().any(|&(count, _)| count > 1) {
            for path in &routes.paths {
                let parts = path.steps.iter().map(|step| match step {
                    wiring::Step::Segment { cable, .. } => cable,
                    wiring::Step::Crossing { panel, .. } => panel,
                });
                for chain in [&path.start.chain, &path.end.chain]
                    .into_iter()
                    .chain(parts)
                {
                    for (depth, term) in wiring::terms_along(source, root, chain)
                        .into_iter()
                        .enumerate()
                        .skip(1)
                    {
                        if declarations.contains_key(&term) {
                            on_route.entry(term).or_default().insert(&chain[..depth]);
                        }
                    }
                }
            }
        }
        let mut placed = Vec::new();
        let mut names: BTreeMap<_, Option<String>> = self
            .modes
            .obligations
            .iter()
            .filter(|clause| clause.property == P::PreferredMode)
            .map(|clause| (clause.target.clone(), None))
            .collect();
        for (&term, &(count, block)) in declarations {
            // A unique declaration may hold a wire to the route without
            // containing any of its physical parts.
            let owners = if count == 1 {
                let Some(chain) = one_placement(term)? else {
                    return Ok(None);
                };
                vec![chain]
            } else {
                let Some(chains) = on_route.remove(&term) else {
                    return Ok(None);
                };
                if chains.len() as u128 != count {
                    return Ok(None);
                }
                chains.into_iter().map(<[LocalCell]>::to_vec).collect()
            };
            for chain in owners {
                if chain.is_empty()
                    || wiring::terms_along(source, root, &chain).last() != Some(&term)
                {
                    return Ok(None);
                }
                let prefix = wiring::render_chain(source, root, &chain);
                if self.requests.contains(&prefix)
                    || self.owners.insert(prefix.clone(), (term, chain)).is_some()
                {
                    return Ok(None);
                }
                for clause in &block.obligations {
                    if clause.property == P::PreferredMode {
                        if names
                            .insert(
                                super::super::least::join(&prefix, &clause.target),
                                Some(prefix.clone()),
                            )
                            .is_some_and(|previous| previous.as_deref() != Some(prefix.as_str()))
                        {
                            return Ok(None);
                        }
                    } else if !super::hard_requirement(clause.property) {
                        return Ok(None);
                    }
                }
                placed.push((prefix, block));
            }
        }
        self.modes = super::merge_shared_path_constraints(&self.modes, &placed)?;
        Ok(Some(self))
    }
}

pub(crate) type StockBindings = BTreeMap<String, Arc<BoundSpecification>>;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum References {
    Single(BTreeMap<String, String>),
    Product(BTreeMap<String, BTreeMap<String, String>>),
}

impl References {
    pub(crate) fn by_request(
        self,
        slots: &[Slot<'_>],
    ) -> Result<BTreeMap<String, BTreeMap<String, String>>> {
        match self {
            Self::Single(held) => {
                let [slot] = slots else {
                    anyhow::bail!("ranked stock mode bindings lack request coordinates");
                };
                Ok(BTreeMap::from([(slot.target.clone(), held)]))
            }
            Self::Product(held) => Ok(held),
        }
    }
}

pub(crate) struct Inputs {
    pub(crate) scope: Scope,
    pub(crate) alternatives: BTreeMap<String, StockBindings>,
}

impl Inputs {
    pub(crate) fn bind(cx: &BuildCx<'_>, authored: &Evaluated) -> Result<Option<Self>> {
        let Some(slots) = verilog_link_requests::named_stock_slots(&authored.root)? else {
            return Ok(None);
        };
        let has_scoped_modes = authored
            .scoped
            .iter()
            .any(|clause| !super::is_orthogonal_non_mode_clause(clause.obligation.property));
        let Some(mut scope) = Scope::from_root(
            &authored.root,
            !authored.scoped_domains.is_empty(),
            has_scoped_modes,
            &slots,
        ) else {
            return Ok(None);
        };
        if authored.scoped.iter().any(|clause| {
            !super::is_orthogonal_non_mode_clause(clause.obligation.property) && clause.has_set()
        }) {
            let root = cx.ids().root();
            let mut requests = BTreeSet::new();
            for name in &scope.requests {
                let Some(at) = resolve_from(cx, root, name)? else {
                    return Ok(None);
                };
                if !at.tail.is_empty() || at.chain.is_empty() {
                    return Ok(None);
                }
                requests.insert(at.chain.into_iter().map(|(_, cell)| cell).collect());
            }
            let Some(cables) =
                selectors::source_root_sets(cx, authored, &requests, &mut scope.modes)?
            else {
                return Ok(None);
            };
            scope.selector_cables = cables;
            scope.has_root_net_sets = true;
        } else if has_scoped_modes {
            let Some(blocks) = super::named_preference_blocks(authored, &scope.modes)? else {
                return Ok(None);
            };
            if !Scope::blocks_admissible(
                cx.ids().root(),
                blocks.iter().map(|(&author, block)| (author, block)),
            ) {
                return Ok(None);
            }
        }
        let Some(alternatives) = bind_alternatives(cx, slots)? else {
            return Ok(None);
        };
        let inputs = Self {
            scope,
            alternatives,
        };
        Ok(inputs.length_proof()?.is_some().then_some(inputs))
    }

    pub(crate) fn length_proof(&self) -> Result<Option<LengthProof>> {
        let mut varies = false;
        for bindings in self.alternatives.values() {
            let Some(proof) = length_proof(bindings)? else {
                return Ok(None);
            };
            varies |= matches!(proof, LengthProof::Varies);
        }
        Ok(Some(if varies {
            LengthProof::Varies
        } else {
            LengthProof::Same
        }))
    }

    pub(crate) fn decide(
        &self,
        cx: &BuildCx<'_>,
        clauses: &Evaluated,
        mode: fabric_model::optical::ConstraintMode,
    ) -> Result<Option<(Scope, Decision)>> {
        let root = cx.ids().root();
        let mut placed = BTreeSet::new();
        for name in &self.scope.requests {
            let Some(at) = resolve_from(cx, root, name)? else {
                return Ok(None);
            };
            if !at.tail.is_empty() || at.chain.is_empty() {
                return Ok(None);
            }
            let chain: Vec<_> = at.chain.iter().map(|&(_, cell)| cell).collect();
            if !placed.insert(chain) {
                return Ok(None);
            }
        }
        let has_scoped_modes = clauses
            .scoped
            .iter()
            .any(|clause| !super::is_orthogonal_non_mode_clause(clause.obligation.property));
        let blocks = if !has_scoped_modes || self.scope.has_root_net_sets {
            BTreeMap::new()
        } else {
            let Some(blocks) = super::named_preference_blocks(clauses, &self.scope.modes)? else {
                return Ok(None);
            };
            blocks
        };
        let declarations: BTreeMap<_, _> = blocks
            .iter()
            .map(|(&term, block)| (term, (cx.ids().block(term).placements, block)))
            .collect();
        let mut first = BTreeMap::new();
        for (&term, &(count, _)) in &declarations {
            if count != 1 {
                continue;
            }
            let Some(prefix) = super::super::least::natural_prefix(cx, term) else {
                return Ok(None);
            };
            let Some(owner) =
                resolve_from(cx, root, &prefix)?.filter(|owner| owner.tail.is_empty())
            else {
                return Ok(None);
            };
            first.insert(
                term,
                owner.chain.into_iter().map(|(_, cell)| cell).collect(),
            );
        }
        let named_ends = |name: &str, owner: Option<&[LocalCell]>| {
            if let Some(owner) = owner {
                let Some(net) = resolve_from(cx, root, name)? else {
                    return Ok(None);
                };
                if !net
                    .chain
                    .iter()
                    .map(|&(_, cell)| cell)
                    .take(owner.len())
                    .eq(owner.iter().copied())
                {
                    return Ok(None);
                }
            }
            super::named_net_ends(cx, root, name)
        };
        let Some(local_nets) = Scope::single_owner_nets(cx, &declarations, &first) else {
            return Ok(None);
        };
        let Some(routes) = complete_routes(
            cx,
            placed,
            &self.scope,
            local_nets,
            |term| Some(cx.ids().block(term).placements),
            |term| {
                Ok(cx
                    .get::<Bound>(term)?
                    .as_ref()
                    .as_ref()
                    .map(|part| part.specification.terminals.len()))
            },
            named_ends,
        )?
        else {
            return Ok(None);
        };
        let Some(scope) =
            self.scope
                .clone()
                .place_on_routes(cx, &routes, &declarations, |term| Ok(first.remove(&term)))?
        else {
            return Ok(None);
        };
        let Some(length) = self.length_proof()? else {
            return Ok(None);
        };
        let catalog = fabric_model::authored_connectors::design_connector_catalog(
            &cx.registry().authored_connectors(),
        )
        .map_err(anyhow::Error::msg)?;
        let decision = decide(
            cx,
            &scope,
            &routes,
            length,
            mode,
            &catalog,
            |name, boundary| {
                let owner = if let Some(prefix) = boundary {
                    let Some((_, path)) = scope.owners.get(prefix) else {
                        return Ok(None);
                    };
                    Some(path.as_slice())
                } else {
                    None
                };
                named_ends(name, owner)
            },
            |term, _| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
        )?;
        Ok(decision.map(|decision| (scope, decision)))
    }

    /// The alternatives are not placements. Intern them alongside the bound
    /// parts already retained in the ordinary specification/binding tables.
    pub(crate) fn retain(
        &self,
        bindings: &mut crate::model_store::TermBindings,
    ) -> Result<References> {
        retain_alternatives(&self.alternatives, bindings)
    }
}

pub(crate) fn bind_alternatives(
    cx: &BuildCx<'_>,
    slots: Vec<Slot<'_>>,
) -> Result<Option<BTreeMap<String, StockBindings>>> {
    let mut alternatives = BTreeMap::new();
    for slot in slots {
        let Some(request) = resolve_from(cx, cx.ids().root(), &slot.target)? else {
            return Ok(None);
        };
        let Some(&(owner, cell)) = request.chain.last() else {
            return Ok(None);
        };
        if !request.tail.is_empty() {
            return Ok(None);
        }
        let request = cx.ids().child(owner, cell);
        let held = cx.get::<Bound>(request)?;
        let Some(request_spec) = super::super::parts::bound_of(&held) else {
            return Ok(None);
        };
        if request_spec.specification.kind != ComponentKind::LinkRequest {
            return Ok(None);
        }
        let module = &cx.design().modules[cx.ids().name(request)];
        let ports = crate::verilog::port_interfaces(module)?;
        let parameters = crate::verilog::parameters(module, None)?;
        let mut options = BTreeMap::new();
        for id in slot.allowed {
            let clause = slot
                .clauses
                .iter()
                .find(|clause| clause.property == P::AllowedCableStock)
                .context("missing allowed stock clause")?;
            verilog_link_requests::validate_stock_id(
                clause,
                &request_spec.specification,
                cx.registry(),
                &id,
            )?;
            options.insert(
                id.clone(),
                Arc::new(cx.registry().bind(&id, &ports, &parameters)?),
            );
        }
        alternatives.insert(slot.target, options);
    }
    Ok(Some(alternatives))
}

pub(crate) fn retain_alternatives(
    alternatives: &BTreeMap<String, StockBindings>,
    bindings: &mut crate::model_store::TermBindings,
) -> Result<References> {
    let mut tables = crate::verilog_persistence::ComponentTables::default();
    let mut references = BTreeMap::new();
    for (request, options) in alternatives {
        let by_stock = options
            .iter()
            .map(|(id, bound)| Ok((id.clone(), tables.add(request, bound)?)))
            .collect::<Result<_>>()?;
        references.insert(request.clone(), by_stock);
    }
    let (specifications, bound) = tables.into_values()?;
    for (id, value) in specifications.as_object().expect("specification table") {
        let existing = bindings
            .specifications
            .entry(id.clone())
            .or_insert_with(|| value.clone());
        ensure!(
            *existing == *value,
            "conflicting specification for stock {id}"
        );
    }
    for (id, value) in bound.as_object().expect("binding table") {
        let existing = bindings
            .bindings
            .entry(id.clone())
            .or_insert_with(|| value.clone());
        ensure!(*existing == *value, "conflicting binding for stock {id}");
    }
    if references.len() == 1 {
        Ok(References::Single(
            references.into_values().next().expect("one request"),
        ))
    } else {
        Ok(References::Product(references))
    }
}

#[derive(Clone, Copy)]
pub(crate) enum LengthProof {
    Same,
    Varies,
}

/// All alternatives share their physical route. Each different length must
/// carry either its authored value or an explicit reason that it is unknown.
pub(crate) fn length_proof(
    alternatives: &BTreeMap<String, Arc<BoundSpecification>>,
) -> Result<Option<LengthProof>> {
    fn geometry(bound: &BoundSpecification, omit_length: bool) -> BoundSpecification {
        let mut physical = bound.clone();
        physical.specification.id.clear();
        physical.specification.modes.clear();
        for terminal in &mut physical.specification.terminals {
            terminal.modes.clear();
        }
        physical.modes.clear();
        if omit_length {
            physical.facts.remove("length");
            physical.specification.facts.length = None;
        }
        physical
    }
    let Some(first) = alternatives.values().next() else {
        return Ok(None);
    };
    let expected = geometry(first, true);
    let exact = geometry(first, false);
    let mut varies = false;
    for (id, bound) in alternatives {
        if id != &bound.specification.id || geometry(bound, true) != expected {
            return Ok(None);
        }
        varies |= geometry(bound, false) != exact;
    }
    if !varies {
        return Ok(Some(LengthProof::Same));
    }
    for (id, bound) in alternatives {
        crate::verilog_cable_rows::cable_length(id, bound)?;
    }
    Ok(Some(LengthProof::Varies))
}

pub(crate) enum Decision {
    Selected(CableChoices, Option<LengthAssessment>),
    Rejected(Option<String>, anyhow::Error),
    Incomplete(anyhow::Error),
}

pub(crate) struct ClosedRoutes {
    pub(crate) paths: Vec<wiring::LanePath>,
    root_nets: super::NetCables,
    weighted: Vec<inventory::Class>,
    grouped: bool,
}

impl ClosedRoutes {
    pub(crate) fn has_weighted_routes(&self) -> bool {
        !self.weighted.is_empty()
    }

    fn witnesses(&self) -> impl Iterator<Item = &wiring::LanePath> {
        self.paths
            .iter()
            .chain(self.weighted.iter().flat_map(inventory::Class::witnesses))
    }
}

fn single_cable_on_net(ends: &[super::Attached]) -> Option<&[LocalCell]> {
    let mut attached = ends.iter().filter(|end| end.kind == ComponentKind::Cable);
    let (Some(cable), None) = (attached.next(), attached.next()) else {
        return None;
    };
    Some(cable.leaf.chain.as_slice())
}

pub(crate) fn complete_routes(
    source: &impl ModeSource,
    mut seeds: BTreeSet<Vec<LocalCell>>,
    scope: &Scope,
    local_nets: BTreeMap<String, &[LocalCell]>,
    placements_of: impl Fn(TermKey) -> Option<u128>,
    mut terminals_of: impl FnMut(TermKey) -> Result<Option<usize>>,
    mut named_ends: impl FnMut(&str, Option<&[LocalCell]>) -> Result<Option<Vec<super::Attached>>>,
) -> Result<Option<ClosedRoutes>> {
    let root = source.root();
    let mut counts = BTreeMap::new();
    let total = default_route::cable_count(source, root, &mut counts)?;
    let mut root_nets = super::NetCables::new();
    for clause in scope
        .modes
        .obligations
        .iter()
        .filter(|o| o.kind == ObjectKind::Net)
    {
        if root_nets.contains_key(&clause.target) {
            continue;
        }
        let cable = if let Some(wire) = scope.selector_cables.get(&clause.target) {
            if !seeds.contains(wire.chain.as_slice()) {
                seeds.insert(wire.chain.clone());
            }
            wire.cable.clone()
        } else {
            let Some(ends) = named_ends(&clause.target, None)? else {
                return Ok(None);
            };
            let Some(chain) = single_cable_on_net(&ends) else {
                return Ok(None);
            };
            seeds.insert(chain.to_vec());
            wiring::render_chain(source, root, chain)
        };
        root_nets.insert(clause.target.clone(), BTreeSet::from([cable]));
    }
    let mut local_seeds = BTreeSet::new();
    for (name, owner) in local_nets {
        let Some(ends) = named_ends(&name, Some(owner))? else {
            return Ok(None);
        };
        let Some(chain) = single_cable_on_net(&ends) else {
            return Ok(None);
        };
        local_seeds.insert(chain.to_vec());
    }
    let mut visited = BTreeSet::new();
    let mut paths = Vec::new();
    let mut grouped = false;
    for seed in seeds.iter().chain(local_seeds.iter()) {
        if visited.contains(seed) {
            // A previously proved component already contains this cable.
            continue;
        }
        let Some(component) = installed_component(source, root, seed, &visited, &mut terminals_of)?
        else {
            return Ok(None);
        };
        grouped |= component.grouped;
        visited.extend(component.cables);
        paths.extend(component.paths);
    }
    if (visited.len() as u128) > total {
        return Ok(None);
    }
    let mut weighted = Vec::new();
    if (visited.len() as u128) < total {
        let occupied = default_route::covered_prefixes(visited.iter().map(Vec::as_slice));
        let seed = default_route::first_seed(source, root, &counts, &occupied)?;
        let complement = installed_component(source, root, &seed, &visited, &mut terminals_of)?;
        if let Some(component) =
            complement.filter(|c| c.cables.len() as u128 == total - visited.len() as u128)
        {
            grouped |= component.grouped;
            paths.extend(component.paths);
        } else {
            for seed in cross_owner_seeds(source, &counts, &occupied)? {
                if visited.contains(&seed) {
                    continue;
                }
                if let Some(component) =
                    installed_component(source, root, &seed, &visited, &mut terminals_of)?
                {
                    grouped |= component.grouped;
                    visited.extend(component.cables);
                    paths.extend(component.paths);
                }
            }
            if visited.len() as u128 > total {
                return Ok(None);
            }
            if (visited.len() as u128) < total {
                let Some(classes) =
                    inventory::prove(source, &counts, &visited, placements_of, &mut terminals_of)?
                else {
                    return Ok(None);
                };
                grouped |= classes.iter().any(|class| class.grouped);
                weighted = classes;
            }
        }
    }
    paths.iter_mut().for_each(orient_direct);
    Ok((!paths.is_empty()).then_some(ClosedRoutes {
        paths,
        root_nets,
        weighted,
        grouped,
    }))
}

/// Find residual routes by the local contacts of the root and the
/// explicitly occupied partial scopes. The same local contacts can serve
/// many placing prefixes, without recursing into unselected placements.
fn cross_owner_seeds(
    source: &impl ModeSource,
    counts: &BTreeMap<TermKey, u128>,
    occupied: &BTreeMap<&[LocalCell], u128>,
) -> Result<BTreeSet<Vec<LocalCell>>> {
    let root = source.root();
    let scopes = occupied.iter().filter_map(|(&prefix, &covered)| {
        let term = *wiring::terms_along(source, root, prefix)
            .last()
            .expect("an occupied scope");
        (covered < counts[&term]).then_some((prefix, term))
    });
    let mut contacts = BTreeMap::<_, BTreeSet<Vec<LocalCell>>>::new();
    let mut seeds = BTreeSet::new();
    for (prefix, scope) in std::iter::once((&[][..], root)).chain(scopes) {
        if let std::collections::btree_map::Entry::Vacant(entry) = contacts.entry(scope) {
            let mut local = BTreeSet::new();
            default_route::owned_routes::visit_cross_owner_contacts(source, scope, |seed, _| {
                local.insert(seed.to_vec());
                Ok(())
            })?;
            entry.insert(local);
        }
        seeds.extend(
            contacts[&scope]
                .iter()
                .map(|seed| prefix.iter().chain(seed).copied().collect::<Vec<_>>()),
        );
    }
    Ok(seeds)
}

fn installed_component(
    source: &impl ModeSource,
    root: TermKey,
    seed: &[LocalCell],
    covered: &BTreeSet<Vec<LocalCell>>,
    terminals_of: &mut impl FnMut(TermKey) -> Result<Option<usize>>,
) -> Result<Option<PhysicalComponent>> {
    let traced = default_route::trace_seed(source, root, seed);
    let path = if root == source.root() {
        traced?
    } else {
        // An attempted local closure can still belong to an enclosing
        // term. The local census may only use reciprocal paths it proves.
        traced.ok().flatten()
    };
    let Some(path) = path else {
        return Ok(None);
    };
    let mut cables = BTreeSet::new();
    for cable in path.cables() {
        if covered.contains(cable) || !cables.insert(cable.clone()) {
            return Ok(None);
        }
        let term = *wiring::terms_along(source, root, cable)
            .last()
            .expect("a cable term");
        match terminals_of(term)? {
            Some(2) => {
                if root != source.root() {
                    for pin in [super::LocalPin(0), super::LocalPin(1)] {
                        if !wiring::terminal_net_closes_in(source, root, cable, pin)? {
                            return Ok(None);
                        }
                    }
                }
            }
            Some(pins) if pins > 2 => {
                return grouped_lanes::component_paths(
                    source,
                    root,
                    seed,
                    |chain| covered.contains(chain),
                    |term, _| terminals_of(term),
                );
            }
            _ => return Ok(None),
        }
    }
    Ok(cables.contains(seed).then_some(PhysicalComponent {
        paths: vec![path],
        cables,
        grouped: false,
    }))
}

fn orient_direct(path: &mut wiring::LanePath) {
    // A direct cable is emitted in specification-terminal order. The
    // reciprocal trace may have reached its second face first.
    if let [wiring::Step::Segment { from, to, .. }] = path.steps.as_mut_slice() {
        if *to == super::LocalPin(0) {
            std::mem::swap(&mut path.start, &mut path.end);
            std::mem::swap(from, to);
        }
    }
}

pub(crate) fn decide(
    source: &impl ModeSource,
    scope: &Scope,
    closed: &ClosedRoutes,
    length: LengthProof,
    mode: fabric_model::optical::ConstraintMode,
    catalog: &fabric_model::breakout::CheckedConnectorCatalog,
    named_ends: impl FnMut(&str, Option<&str>) -> Result<Option<Vec<super::Attached>>>,
    bound_of: impl FnMut(TermKey, &[LocalCell]) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<Decision>> {
    decide_with_objectives(
        source,
        scope,
        closed,
        length,
        mode,
        catalog,
        &[OBJECTIVE.to_owned()],
        named_ends,
        bound_of,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decide_with_objectives(
    source: &impl ModeSource,
    scope: &Scope,
    closed: &ClosedRoutes,
    length: LengthProof,
    mode: fabric_model::optical::ConstraintMode,
    catalog: &fabric_model::breakout::CheckedConnectorCatalog,
    objectives: &[String],
    mut named_ends: impl FnMut(&str, Option<&str>) -> Result<Option<Vec<super::Attached>>>,
    mut bound_of: impl FnMut(TermKey, &[LocalCell]) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<Decision>> {
    let root = source.root();
    let term_at = |chain| {
        *wiring::terms_along(source, root, chain)
            .last()
            .expect("a placed part")
    };
    let paths: Vec<_> = closed.witnesses().collect();
    // A direct route always carries its geometry in the physical cable row,
    // including when all its stock lengths agree and calibration is absent.
    let mut needs_geometry = closed.grouped
        || closed.has_weighted_routes()
        || matches!(length, LengthProof::Varies)
        || paths.iter().any(|path| path.steps.len() == 1);
    for path in &paths {
        let mut mode_shape = None;
        for end in [&path.start, &path.end] {
            let Some(bound) = bound_of(term_at(&end.chain), &end.chain)? else {
                return Ok(None);
            };
            if !bound.specification.kind.is_device()
                || bound
                    .specification
                    .modes
                    .iter()
                    .any(|mode| mode.forwarding_latency.is_some() || mode.optic_latency.is_some())
            {
                return Ok(None);
            }
            // A stock can select an optic with a different budget even when
            // every alternative states the same cable length.
            needs_geometry |= bound.specification.modes.iter().any(|mode| {
                mode.max_channel_insertion_loss.is_some()
                    || mode.reach.is_some()
                    || mode.fiber_type.is_some()
            });
        }
        for chain in path.cables() {
            let Some(bound) = bound_of(term_at(chain), chain)? else {
                return Ok(None);
            };
            if crate::verilog_harness::is_harness(&bound)
                || !closed.grouped && !super::direct_cable_shape(source, term_at(chain), &bound)?
            {
                return Ok(None);
            }
            for mode in bound.modes.values() {
                let mut shape = mode.clone();
                shape.rate_bps = None;
                if mode_shape.get_or_insert_with(|| shape.clone()) != &shape {
                    return Ok(None);
                }
            }
        }
    }
    let path_names: BTreeSet<_> = closed
        .paths
        .iter()
        .flat_map(wiring::LanePath::cables)
        .map(|chain| wiring::render_chain(source, root, chain))
        .collect();
    // The root net attachments already seeded the proved routes. Each local
    // net must also belong to its declaring placement and the covered routes.
    let mut net_cables = closed.root_nets.clone();
    for clause in scope
        .modes
        .obligations
        .iter()
        .filter(|o| o.kind == ObjectKind::Net)
    {
        if net_cables.contains_key(&clause.target) {
            continue;
        }
        let Some(boundary) = clause.scope.as_deref() else {
            return Ok(None);
        };
        let Some(actual) = named_ends(&clause.target, Some(boundary))? else {
            return Ok(None);
        };
        let cables = super::attached_cables(source, root, &actual);
        if !scope.owners.contains_key(boundary)
            || cables.len() != 1
            || !cables.is_subset(&path_names)
        {
            return Ok(None);
        }
        net_cables.insert(clause.target.clone(), cables);
    }
    let mut routes = super::RouteSet::new();
    let mut direct_cables = BTreeMap::new();
    for path in &paths {
        if let [wiring::Step::Segment { cable, .. }] = path.steps.as_slice() {
            let name = wiring::render_chain(source, root, cable);
            direct_cables.insert(name, cable.clone());
        } else {
            super::insert_route(source, root, &mut routes, (*path).clone())?;
        }
    }
    if routes.len() + direct_cables.len() != paths.len() {
        return Ok(None);
    }
    let cable_count = paths
        .iter()
        .flat_map(|path| path.cables())
        .collect::<BTreeSet<_>>()
        .len();
    let mut failure = None;
    let result =
        super::select_closed_paths(
            source,
            (root, ""),
            &scope.modes,
            objectives,
            routes,
            direct_cables,
            super::PathChoices {
                modes: BTreeMap::new(),
                net_cables,
                templates: BTreeMap::new(),
                grouped_paths_checked_in_order: closed.grouped,
            },
            false,
            Some(&mut failure),
            |chain, name, mates| {
                Ok(super::cable_domain_for_placements(
                    source,
                    root,
                    chain,
                    name,
                    mates,
                    &mut bound_of,
                )?
                .filter(|domain| !domain.candidates.is_empty()))
            },
        );
    match result {
        Ok(Some(selection)) if selection.modes.len() == cable_count => {
            let mut choices = super::path_assessments(source, "", &scope.modes, selection)?;
            let optic = if needs_geometry {
                let counted = closed.paths.iter().map(|path| (path, 1)).chain(
                    closed
                        .weighted
                        .iter()
                        .flat_map(|class| class.bytewise.iter().map(|path| (path, class.copies))),
                );
                let Some(optic) =
                    optical::assess(source, counted, mode, catalog, &choices, &mut bound_of)?
                else {
                    return Ok(None);
                };
                Some(optic)
            } else {
                None
            };
            for class in &closed.weighted {
                class.retain_defaults(source, &mut choices)?;
            }
            Ok(Some(Decision::Selected(choices, optic)))
        }
        Ok(_) => Ok(None),
        Err(error) if error.is::<crate::verilog_constraints::ConstraintRejection>() => {
            match failure {
                Some(ModeFailureSite::Cable(name)) if scope.requests.contains(&name) => {
                    Ok(Some(Decision::Rejected(Some(name), error)))
                }
                Some(ModeFailureSite::Cable(_) | ModeFailureSite::PassivePath(_)) => {
                    Ok(Some(Decision::Rejected(None, error)))
                }
                _ => Err(error).context("unproved stock-mode candidate rejection"),
            }
        }
        Err(error)
            if error
                .downcast_ref::<ConstraintFailure>()
                .is_some_and(|failure| {
                    failure.class == ConstraintFailureClass::IncompleteFacts
                }) =>
        {
            Ok(Some(Decision::Incomplete(error)))
        }
        Err(error) => Err(error).context("unproved stock-mode candidate rejection"),
    }
}
