//! Native candidate specialization and physical evaluation for installation search.

use crate::build::{self, uncomposed, BuildCx};
use anyhow::{ensure, Context, Result};
use fabric_verilog::{
    constraints::{ConstraintProperty, Evaluated, ObjectKind},
    elaborate::BlockDesign,
    project::Project,
    specification::SpecificationRegistry,
};
use std::collections::BTreeMap;

pub(crate) struct CandidateInstallation {
    pub structure: crate::build::term_build::ResolvedStructure,
    pub model: fabric_model::normalized::Model,
    pub checks: crate::build::term_build::Checks,
    pub bindings: crate::model_store::TermBindings,
    pub network_preferences: Vec<crate::verilog_constraints::PreferenceAssessment>,
    /// The 7 producer installation-choice assessment JSON values consumed by `write_choice_evidence`.
    pub choice_assessments: std::collections::BTreeMap<String, serde_json::Value>,
    /// The 3 per-definition choice facts (`link_requests`, `constrained_net_bindings`, `named_net_ancestry`).
    pub choice_term_facts: crate::term_graph::TermGraphs,
}

#[allow(clippy::too_many_lines)]
pub(crate) fn lower_installation_candidate(
    project: &Project,
    blocks: &BlockDesign,
    registry: &SpecificationRegistry,
    mode: fabric_model::optical::ConstraintMode,
    evaluated: &mut Option<Evaluated>,
) -> Result<CandidateInstallation> {
    let instances = blocks.tree.flat_instances();
    crate::verilog::check_physical_top(blocks)?;
    let scoped: &Evaluated = match evaluated {
        Some(clauses) => clauses,
        None => evaluated.insert(build::scoped::evaluate(project, blocks)?),
    };
    let first_hard_pin = scoped.scoped.iter().position(|entry| {
        entry.obligation.property == ConstraintProperty::PhysicalPort
            && entry.obligation.kind == ObjectKind::Pin
            && matches!(
                entry.obligation.target,
                fabric_verilog::constraints::ClauseTarget::Set(_)
            )
    });
    let first_fixed_route = scoped.scoped.iter().position(|entry| {
        crate::verilog_fixed_routes::relevant(entry.obligation.property)
            && matches!(
                entry.obligation.target,
                fabric_verilog::constraints::ClauseTarget::Set(_)
            )
    });
    if matches!((first_fixed_route, first_hard_pin), (Some(route_pos), Some(pin_pos)) if route_pos < pin_pos)
    {
        crate::verilog_route_choice::reject_multi_target_fixed_routes(scoped)?;
    }
    build::port_pools::reject_multi_target_hard_pin(scoped)?;
    crate::verilog_route_choice::reject_multi_target_fixed_routes(scoped)?;
    let spec_cx = BuildCx::for_compilation(blocks, registry)?;
    let first = build::type_checks::first_instances(&spec_cx)?;
    build::type_checks::validate_specifications(&spec_cx, &first)?;
    fabric_model::stage_timing::mark("lower_scoped_constraints");
    let objectives = project.manifest.objectives.as_slice();
    let strict = matches!(mode, fabric_model::optical::ConstraintMode::Strict);
    let allow_first_clean = objectives.is_empty() && strict;
    let authored = (blocks, scoped);
    let ranks_modes = build::port_pools::port_mode_objectives(objectives);
    let has_port_objective = objectives.iter().any(|o| o == "RT_PREFERRED_PORT");
    let mut placed_from_ports = false;
    let placed_constraints = if !strict && objectives.is_empty() && !scoped.scoped.is_empty() {
        if let Some(placed) = build::specialize::place_warning_stock(
            &BuildCx::for_compilation(blocks, registry)?,
            scoped,
        )? {
            Some(placed)
        } else {
            let placed = build::port_pools::place_scoped_ports(
                &BuildCx::for_compilation(blocks, registry)?,
                scoped,
                ranks_modes,
            )?;
            placed_from_ports = placed.is_some();
            placed
        }
    } else if !scoped.scoped.is_empty() {
        let placed = build::port_pools::place_scoped_ports(
            &BuildCx::for_compilation(blocks, registry)?,
            scoped,
            ranks_modes,
        )?;
        placed_from_ports = placed.is_some();
        placed
    } else {
        None
    };
    let scoped = placed_constraints.as_ref().unwrap_or(scoped);
    let port_mode = ranks_modes
        && build::port_pools::port_mode_constraints(&scoped.root, !scoped.scoped.is_empty());
    let ranked_rack_ports = strict
        && build::port_pools::port_rack_objectives(objectives)
        && build::port_pools::port_rack_constraints(&scoped.root, !scoped.scoped.is_empty())
        && scoped.scoped_domains.is_empty();
    let ranked_ports = has_port_objective;
    let independent_ports = allow_first_clean
        || ranked_ports
        || port_mode
        || ranked_rack_ports
        || build::port_pools::has_pin_bindings(scoped)
        || build::model_checks::has_pools(&BuildCx::for_compilation(blocks, registry)?)?;
    use crate::build::specialize::StockPolicy;
    // Fixed pathways vary segment choices, while an installed-stock net names
    // a wire on the same physical installation in every route candidate.
    let installed_stock_routes = crate::verilog_link_requests::ranks_stock_with_route(objectives)
        && crate::verilog_route_choice::has_permitted_routes(&scoped.root)
        && scoped.scoped.iter().any(|binding| {
            binding.obligation.property == ConstraintProperty::PreferredCableStock
                && binding.obligation.kind == ObjectKind::Net
                && !binding.has_set()
        })
        && scoped
            .scoped
            .iter()
            .all(|binding| !crate::verilog_fixed_routes::relevant(binding.obligation.property));
    use build::{
        passive_requirements::stock_modes,
        scoped::net_bindings::installed_stock::request as scoped_request,
    };
    let scoped_request_stock = if strict
        && objectives == ["RT_PREFERRED_CABLE_STOCK"]
        && scoped_request::is_scoped_search(scoped)?
    {
        let slot =
            scoped_request::slot(&scoped.root)?.context("scoped stock has no named request")?;
        let target = slot.target.clone();
        let alternatives = stock_modes::bind_alternatives(
            &BuildCx::for_compilation(blocks, registry)?,
            vec![slot],
        )?
        .context("scoped stock request has no bound alternatives")?;
        ensure!(
            scoped_request::equivalent_except_length(&alternatives[&target])?,
            build::specialize::stock_search_refusal(instances)
        );
        Some((target, alternatives))
    } else {
        None
    };
    let has_stock_objective = objectives.iter().any(|o| o == "RT_PREFERRED_CABLE_STOCK");
    let has_mode_objective = objectives.iter().any(|o| o == "RT_PREFERRED_MODE");
    let has_rack_objective = objectives.iter().any(|o| o == "RT_PREFERRED_RACK_U");
    let has_route_objective = objectives.iter().any(|o| o == "RT_PREFERRED_ROUTE");
    use build::fixed_routes_terms::stock as fixed_stock;
    let has_required_stock_routes = fixed_stock::has_required_route(&scoped.root);
    let named_stock_product_routes = !installed_stock_routes
        && crate::verilog_link_requests::named_stock_slots(&scoped.root)?.is_some_and(|slots| {
            crate::verilog_route_choice::exact_named_product(&scoped.root, &slots)
        });
    let paired_stock_route = !installed_stock_routes
        && has_stock_objective
        && has_route_objective
        && !scoped.scoped.iter().any(|clause| {
            crate::verilog_route_choice::route_choice_property(clause.obligation.property)
        })
        && named_stock_product_routes;
    let fixed_stock = if strict
        && !has_mode_objective
        && (objectives == ["RT_PREFERRED_CABLE_STOCK"]
            || (has_required_stock_routes
                && (allow_first_clean
                    || (!has_stock_objective && !has_route_objective)
                    || paired_stock_route)))
        && scoped_request_stock.is_none()
    {
        fixed_stock::bind(blocks, registry, scoped, paired_stock_route)?
    } else {
        None
    };
    let stock_mode_inputs = if has_mode_objective {
        let cx = BuildCx::for_compilation(blocks, registry)?.with_scoped(scoped);
        stock_modes::Inputs::bind(&cx, scoped)?.filter(|inputs| {
            has_stock_objective
                || inputs
                    .alternatives
                    .values()
                    .any(|options| options.len() > 1)
        })
    } else {
        None
    };
    let alternative_stocks =
        if stock_mode_inputs.is_none() && fixed_stock.is_none() && scoped_request_stock.is_none() {
            let initial_cx = BuildCx::for_compilation(blocks, registry)?;
            let placed_stocks = build::specialize::placed_stock_constraints(&initial_cx, scoped)?;
            let has_scoped_stock = scoped.scoped.iter().any(|clause| {
                crate::verilog_link_requests::stock_property(clause.obligation.property)
            });
            let stock_root = placed_stocks.as_ref().unwrap_or(&scoped.root);
            let lr_filtered_root;
            let filtered_stock_root = if stock_root.obligations.iter().any(|o| {
                o.kind == ObjectKind::Cell
                    && crate::verilog_link_requests::stock_property(o.property)
            }) {
                let mut copy = stock_root.clone();
                copy.obligations.retain(|o| {
                    if o.kind != ObjectKind::Cell
                        || !crate::verilog_link_requests::stock_property(o.property)
                    {
                        return true;
                    }
                    let Ok(Some(found)) = build::constraints::resolve(&initial_cx, &o.target)
                    else {
                        return false;
                    };
                    if !found.tail.is_empty() {
                        return false;
                    }
                    let term = build::constraints::term_of(initial_cx.ids(), &found.chain);
                    initial_cx
                        .get::<build::parts::Bound>(term)
                        .ok()
                        .and_then(|b| build::parts::bound_of(&b).map(|s| s.specification.kind))
                        == Some(fabric_verilog::specification::ComponentKind::LinkRequest)
                });
                lr_filtered_root = copy;
                &lr_filtered_root
            } else {
                stock_root
            };
            let slots = if placed_stocks.is_some() || !has_scoped_stock {
                crate::verilog_link_requests::named_stock_slots(filtered_stock_root)?.or(
                    crate::verilog_link_requests::cell_stock_slots(filtered_stock_root)?,
                )
            } else {
                None
            };
            if let Some(slots) = slots.filter(|slots| {
                slots.iter().any(|slot| slot.allowed.len() > 1)
                    || (has_stock_objective && !slots.is_empty())
            }) {
                stock_modes::bind_alternatives(&initial_cx, slots)?
            } else {
                None
            }
        } else {
            None
        };
    let required_stock = has_required_stock_routes && fixed_stock.is_some() && !paired_stock_route;
    let stock_policy = if required_stock {
        StockPolicy::RequiredRoute {
            ranked: has_stock_objective,
        }
    } else if allow_first_clean {
        StockPolicy::NamedStrict
    } else if scoped_request_stock.is_some() {
        StockPolicy::RankedScoped
    } else if has_stock_objective {
        StockPolicy::Ranked {
            allow_single_slot: stock_mode_inputs.is_some() || paired_stock_route,
            exact_route_product: paired_stock_route,
        }
    } else if strict {
        StockPolicy::NamedStrict
    } else {
        StockPolicy::NamedWarn
    };
    let scoped_passive_defaults = if objectives.is_empty()
        && build::passive_requirements::scoped_unranked_scope(
            &scoped.root,
            scoped
                .scoped
                .iter()
                .map(|clause| (clause.obligation.kind, clause.obligation.property)),
        ) {
        let cx = BuildCx::for_compilation(blocks, registry)?.with_scoped(scoped);
        build::passive_requirements::scoped_unranked_source_choices(&cx, &scoped.root)
            .ok()
            .flatten()
    } else {
        None
    };
    let mut selected_cable_modes = BTreeMap::new();
    let mut passive_rejection = None;
    let mut block_modes = None;
    let mut scoped_rooted_hard_modes = false;
    let mut passive_mode_scopes = Default::default();
    let mode_only_objectives: Vec<String> = objectives
        .iter()
        .filter(|o| o.as_str() == "RT_PREFERRED_MODE")
        .cloned()
        .collect();
    let has_bandwidth_clauses = scoped
        .root
        .obligations
        .iter()
        .any(|o| crate::verilog_bandwidth::relevant(o.property))
        || scoped
            .scoped
            .iter()
            .any(|c| crate::verilog_bandwidth::relevant(c.obligation.property));
    let block_specialization = if stock_mode_inputs.is_none()
        && !has_bandwidth_clauses
        && (objectives.is_empty() || !mode_only_objectives.is_empty())
        && !scoped.scoped.is_empty()
    {
        let block_scoped_buf;
        let block_scoped_ref = if !mode_only_objectives.is_empty() {
            let mut filtered = scoped.clone();
            filtered.root.obligations.retain(|o| {
                !build::passive_requirements::is_orthogonal_non_mode_clause(o.property)
            });
            filtered.scoped.retain(|c| {
                !build::passive_requirements::is_orthogonal_non_mode_clause(c.obligation.property)
            });
            block_scoped_buf = filtered;
            &block_scoped_buf
        } else {
            scoped
        };
        let cx = BuildCx::for_compilation(blocks, registry)?.with_scoped(block_scoped_ref);
        let selected = if objectives.is_empty() {
            build::passive_requirements::scoped_rooted_hard_choices(&cx, block_scoped_ref)
        } else {
            build::passive_requirements::ranked_block_choices(
                &cx,
                block_scoped_ref,
                if mode_only_objectives.is_empty() {
                    objectives
                } else {
                    &mode_only_objectives
                },
            )
        };
        match selected {
            Ok(Some(choices)) => {
                let edit = build::specialize::block_cable_modes(&cx, scoped, &choices)?;
                selected_cable_modes = edit.modes;
                passive_mode_scopes = edit.bindings;
                scoped_rooted_hard_modes = objectives.is_empty();
                block_modes = Some(choices);
                Some((edit.design, edit.evaluated))
            }
            Ok(None) => None,
            Err(error) => {
                passive_rejection = Some(error);
                None
            }
        }
    } else {
        None
    };
    let (specialized, stock_choice) = if let Some((block_design, block_eval)) = block_specialization
    {
        let (next_specialized, next_stock) = crate::build::specialize::specialize(
            &block_design,
            &block_eval,
            registry,
            stock_policy,
            true,
            None,
            None,
        )?;
        (
            Some(next_specialized.unwrap_or((block_design, block_eval))),
            next_stock,
        )
    } else {
        crate::build::specialize::specialize(
            blocks,
            scoped,
            registry,
            stock_policy,
            true,
            Some(&mut selected_cable_modes),
            scoped_passive_defaults.as_ref(),
        )?
    };
    let stock_search = stock_choice.active;
    let fixed_stock = fixed_stock.filter(|_| stock_search);
    let alternative_stocks = alternative_stocks.filter(|_| stock_search);
    if fixed_stock.is_some() {
        crate::verilog_link_requests::prove_fixed_route_stock();
    }
    let (blocks, scoped) = match &specialized {
        Some((design, evaluated)) => (design, evaluated),
        None => (blocks, scoped),
    };
    let initial = BuildCx::for_compilation(blocks, registry)?
        .with_scoped(scoped)
        .with_cable_modes(&selected_cable_modes)
        .with_fixed_route_assignment_classes(true)
        .with_outside_domain_groups(strict, true, true, true, true)
        .with_ranked_sparse_witnesses(true)
        .with_ranked_rack_hierarchy(true);
    let (rack_pool_selection, rack_pool_folded_picks) = if ranked_rack_ports {
        let mut selection = crate::verilog_placement_choice::scoped_rack_search(&initial, scoped)?
            .context("ranked rack and port search has no permitted rack starts")?;
        if let crate::verilog_placement_choice::ScopedRackSelection::Folded {
            representative, ..
        } = &mut selection
        {
            representative.source_documents = scoped.root.source_documents.clone();
        }
        let picks = match &selection {
            crate::verilog_placement_choice::ScopedRackSelection::Flat(constraints) => {
                crate::verilog_placement_choice::select(constraints)?;
                Vec::new()
            }
            crate::verilog_placement_choice::ScopedRackSelection::Folded {
                representative,
                slots,
            } => crate::verilog_placement_choice::select_folded(representative, slots)?,
        };
        (Some(selection), picks)
    } else {
        (None, Vec::new())
    };
    let mut prove_port_wiring = ranked_ports;
    let mut ports = if independent_ports {
        build::port_pools::select(&initial, ranked_ports)?
    } else {
        None
    };
    let has_connector_on_pool = build::port_pools::has_connector_position_on_pool(&initial)?;
    let no_authored_ports = !has_port_objective && !build::port_pools::has_pin_bindings(scoped);
    let has_rack_or_route_or_stock_clauses = stock_search
        || crate::verilog_placement_choice::has_rack_choice_clauses(scoped)
        || required_stock
        || crate::verilog_route_choice::has_route_choice_clauses(scoped);
    let symmetric_unranked_unconstrained = no_authored_ports
        && objectives.is_empty()
        && !has_rack_or_route_or_stock_clauses
        && build::port_pools::unpinned_pools_physically_symmetric(&initial)?;
    if ports.is_none()
        && independent_ports
        && !has_connector_on_pool
        && !symmetric_unranked_unconstrained
        && (build::port_pools::has_only_hard_pin_bindings(scoped) || no_authored_ports)
    {
        ports = build::port_pools::select(&initial, true)?;
        prove_port_wiring = ports.is_some();
    }
    if !has_port_objective
        && build::port_pools::has_preferred_pin_bindings(scoped)
        && (ports.is_some()
            || (independent_ports && build::port_pools::select(&initial, true)?.is_some()))
    {
        anyhow::bail!("authored preference RT_PREFERRED_PORT requires its manifest objective");
    }
    let has_pools = build::model_checks::has_pools(&initial)?;
    let multi_pools = has_pools && build::port_pools::any_pool_has_multiple_matchings(&initial)?;
    if ports.is_none() && has_pools && !has_connector_on_pool {
        let symmetric =
            multi_pools && build::port_pools::unpinned_pools_physically_symmetric(&initial)?;
        if has_port_objective
            || (build::port_pools::has_pin_bindings(scoped)
                && !build::model_checks::has_only_fixed_port_assertions(&initial, scoped)?)
            || (multi_pools
                && (!symmetric || !objectives.is_empty() || has_rack_or_route_or_stock_clauses))
        {
            return Err(uncomposed::refusal(
                instances,
                build::model_checks::LADDER_PORTS,
                "step 6",
            ));
        }
    }
    let (derived_ports, rebound_ports, selection) = match ports {
        Some((build::port_pools::Selection::Terms(terms), observation)) => {
            (None, None, Some((terms, observation)))
        }
        Some((build::port_pools::Selection::Placed(placed), observation)) => {
            let (derived, terms, rebound) =
                build::specialize::named_port_bindings(blocks, placed, Some(scoped))?;
            (Some(derived), rebound, Some((terms, observation)))
        }
        None => (None, None, None),
    };
    let scoped = rebound_ports.as_ref().unwrap_or(scoped);
    let (blocks, mut cx) = if let Some(derived) = &derived_ports {
        (
            derived,
            BuildCx::for_compilation(derived, registry)?
                .with_scoped(scoped)
                .with_cable_modes(&selected_cable_modes)
                .with_fixed_route_assignment_classes(true)
                .with_outside_domain_groups(strict, true, true, true, true)
                .with_ranked_sparse_witnesses(true)
                .with_ranked_rack_hierarchy(true),
        )
    } else {
        (blocks, initial)
    };
    let mut port_wiring = None;
    let mut rack_pool_ports = Vec::new();
    let mut selected_port_choices = Vec::new();
    let mut chosen_modes = build::port_pools::CableChoices::default();
    let mut selected_by_name = BTreeMap::new();
    let mut selected_port_observation = None;
    if let Some((selected, observation)) = selection {
        selected_port_observation = Some(observation.clone());
        selected_port_choices.clone_from(&observation.choices);
        if ranked_rack_ports {
            rack_pool_ports.clone_from(&observation.choices);
        }
        selected_by_name.extend(
            selected
                .iter()
                .map(|(term, interfaces)| (cx.ids().name(*term).to_owned(), interfaces.clone())),
        );
        cx = cx.with_selected_pools(selected);
        let has_rack_or_route_or_stock = stock_search
            || crate::verilog_placement_choice::has_rack_choice_clauses(scoped)
            || required_stock
            || crate::verilog_route_choice::has_route_choice_clauses(scoped);
        let wiring = prove_port_wiring.then(|| {
            build::port_pools::ranked_wiring(
                &cx,
                &observation.choices,
                objectives,
                stock_mode_inputs.is_some(),
                has_rack_or_route_or_stock,
            )
        });
        crate::verilog_constraints::observe_port_choices(observation);
        let proof = match wiring.transpose() {
            Ok(proof) => proof,
            Err(failure)
                if failure.is::<crate::verilog_constraints::ConstraintRejection>()
                    || failure.is::<build::port_pools::mating::ExportAgreementError>() =>
            {
                return Err(failure);
            }
            Err(failure) => {
                return Err(failure.context(uncomposed::Uncomposed::new(
                    uncomposed::refusal(instances, build::model_checks::LADDER_PORTS, "step 6")
                        .to_string(),
                )));
            }
        };
        if let Some((wiring, modes, mode_rejection)) = proof {
            port_wiring = Some(wiring);
            chosen_modes = modes;
            if let Some(error) = mode_rejection {
                passive_rejection = Some(error);
            }
        }
    }
    let mut rebind_ranked_mode_scopes = false;
    let mut ranked_passive = false;
    let mut unranked_passive = false;
    let mut ranked_root_modes = None;
    let mut ranked_stock_optical = None;
    let mut ranked_stock_scope = None;
    if let Some(stock_modes) = &stock_mode_inputs {
        ensure!(
            stock_search,
            build::specialize::stock_search_refusal(instances)
        );
        match stock_modes.decide(&cx, scoped, mode).map_err(|error| {
            if error.is::<crate::verilog_constraints::ConstraintRejection>() {
                error
            } else {
                error.context(build::specialize::stock_search_refusal(instances).to_string())
            }
        })? {
            Some((scope, stock_modes::Decision::Selected(choices, optical))) => {
                chosen_modes = choices;
                ranked_passive = true;
                ranked_stock_optical = optical;
                ranked_stock_scope = Some(scope);
            }
            Some((_, stock_modes::Decision::Rejected(cable, error))) => {
                if let Some(cable) = cable {
                    crate::verilog_link_requests::record_checked_stock_rejection(&cable, &error);
                } else {
                    crate::verilog_link_requests::record_stock_route_rejection(&error);
                }
                passive_rejection = Some(error);
            }
            Some((_, stock_modes::Decision::Incomplete(error))) => {
                crate::verilog_link_requests::record_incomplete_stock_input();
                return Err(error);
            }
            None => return Err(build::specialize::stock_search_refusal(instances)),
        }
    }
    if stock_mode_inputs.is_none()
        && block_modes.is_none()
        && passive_rejection.is_none()
        && (!port_mode || chosen_modes.modes.is_empty())
    {
        let mode_scoped_buf;
        let mode_scoped_ref = if !mode_only_objectives.is_empty() {
            let mut filtered = scoped.clone();
            filtered.root.obligations.retain(|o| {
                !build::passive_requirements::is_orthogonal_non_mode_clause(o.property)
            });
            filtered.scoped.retain(|c| {
                !build::passive_requirements::is_orthogonal_non_mode_clause(c.obligation.property)
            });
            mode_scoped_buf = filtered;
            &mode_scoped_buf
        } else {
            scoped
        };
        match build::passive_requirements::ranked_source_choices(
            &cx,
            mode_scoped_ref,
            if mode_only_objectives.is_empty() {
                objectives
            } else {
                &mode_only_objectives
            },
        ) {
            Ok(Some((choices, root_modes))) => {
                ranked_passive = true;
                rebind_ranked_mode_scopes = root_modes.is_none()
                    && scoped
                        .scoped
                        .iter()
                        .any(|clause| clause.term != cx.ids().root().0);
                ranked_root_modes = root_modes;
                chosen_modes = choices;
            }
            Ok(None) => {}
            Err(error) => passive_rejection = Some(error),
        }
    }
    if objectives.is_empty()
        && stock_mode_inputs.is_none()
        && !ranked_passive
        && !port_mode
        && chosen_modes.modes.is_empty()
        && scoped_passive_defaults.is_none()
    {
        match build::passive_requirements::unranked_source_choices(&cx, scoped) {
            Ok(Some(Ok(choices))) => {
                unranked_passive = true;
                chosen_modes = choices;
            }
            Ok(Some(Err(error))) if passive_rejection.is_none() => {
                passive_rejection = Some(error);
            }
            _ => {}
        }
    }
    let mut filled_cable_modes = false;
    if stock_mode_inputs.is_none()
        && !ranked_passive
        && !unranked_passive
        && scoped_passive_defaults.is_none()
        && block_modes.is_none()
        && passive_rejection.is_none()
        && (scoped.root.obligations.iter().any(|o| {
            o.kind == ObjectKind::Net
                && (build::passive_requirements::hard_requirement(o.property)
                    || o.property == ConstraintProperty::PreferredMode)
        }) || scoped.scoped.iter().any(|c| {
            c.obligation.kind == ObjectKind::Net
                && (build::passive_requirements::hard_requirement(c.obligation.property)
                    || c.obligation.property == ConstraintProperty::PreferredMode)
        }))
    {
        let before = (
            chosen_modes.modes.len(),
            chosen_modes.defaults.len(),
            chosen_modes.assessments.len(),
        );
        match build::specialize::fill_hard_cable_modes(
            &cx,
            scoped,
            objectives,
            &selected_cable_modes,
            &mut chosen_modes,
        ) {
            Ok(()) => {
                filled_cable_modes = (
                    chosen_modes.modes.len(),
                    chosen_modes.defaults.len(),
                    chosen_modes.assessments.len(),
                ) != before;
            }
            Err(error) => {
                if error.is::<crate::verilog_constraints::ConstraintRejection>() {
                    passive_rejection = Some(error);
                } else {
                    return Err(error);
                }
            }
        }
    }
    if has_bandwidth_clauses
        && stock_mode_inputs.is_none()
        && (!chosen_modes.modes.is_empty() || !chosen_modes.defaults.is_empty())
    {
        let bw_cables = build::bandwidth::scope_cable_chains(&cx)?;
        let root = cx.ids().root();
        chosen_modes.defaults.clear();
        let mut removed_any = false;
        chosen_modes.modes.retain(|name, _| {
            let is_bw = build::constraints::resolve_from(&cx, root, name)
                .ok()
                .flatten()
                .filter(|at| at.tail.is_empty())
                .is_some_and(|at| {
                    let chain: Vec<_> = at.chain.iter().map(|&(_, c)| c).collect();
                    let terms = build::wiring::terms_along(&cx, root, &chain);
                    (0..chain.len()).any(|k| bw_cables.contains(&(terms[k], chain[k..].to_vec())))
                });
            if is_bw {
                removed_any = true;
            }
            !is_bw
        });
        if chosen_modes.modes.is_empty() {
            ranked_passive = false;
            unranked_passive = false;
            filled_cable_modes = false;
        } else if removed_any && ranked_passive {
            ranked_passive = false;
            filled_cable_modes = true;
        }
    }
    let mode_design;
    let mut mode_terms;
    let mut mode_scoped = None;
    let mut mode_bases = BTreeMap::new();
    let scoped_stock = ranked_stock_scope
        .as_ref()
        .filter(|scope| !scope.owners.is_empty());
    let stock_authorship = (blocks, scoped);
    let mut scoped = scoped;
    let blocks = if unranked_passive
        || !chosen_modes.modes.is_empty()
        || !chosen_modes.defaults.is_empty()
    {
        if let Some(scope) = scoped_stock {
            use build::passive_requirements::{BlockChoices, SharedModeScope};
            let choices = BlockChoices::Shared {
                authors: scope
                    .owners
                    .values()
                    .map(|&(term, _)| (term, cx.ids().name(term).to_owned()))
                    .collect(),
                modes: std::mem::take(&mut chosen_modes),
                scope: SharedModeScope::Placed,
            };
            let edit = build::specialize::block_cable_modes(&cx, scoped, &choices)?;
            let BlockChoices::Shared { modes, .. } = choices else {
                unreachable!()
            };
            chosen_modes = modes;
            passive_mode_scopes = edit.bindings;
            mode_bases = Default::default();
            (mode_design, mode_terms, mode_scoped) =
                (edit.design, edit.modes, Some(edit.evaluated));
        } else {
            let need_rebind = rebind_ranked_mode_scopes
                || !scoped.scoped.is_empty()
                || !scoped.scoped_domains.is_empty();
            (mode_design, mode_terms, mode_scoped, mode_bases) =
                build::specialize::pool_cable_modes(
                    &cx,
                    &chosen_modes,
                    need_rebind.then_some(scoped),
                )?;
        }
        if let Some(evaluated) = &mode_scoped {
            scoped = evaluated;
        }
        for (k, v) in &selected_cable_modes {
            mode_terms.entry(k.clone()).or_insert_with(|| v.clone());
        }
        let updated = BuildCx::for_compilation(&mode_design, registry)?
            .with_scoped(scoped)
            .with_cable_modes(&mode_terms)
            .with_fixed_route_assignment_classes(true)
            .with_outside_domain_groups(strict, true, true, true, true)
            .with_ranked_sparse_witnesses(true)
            .with_ranked_rack_hierarchy(true);
        let mut selected = build::port_pools::SelectedPools::new();
        for term in updated.ids().keys() {
            let name = updated.ids().name(term);
            let base = mode_bases.get(name).map_or(name, String::as_str);
            if let Some(interfaces) = selected_by_name
                .get(name)
                .or_else(|| selected_by_name.get(base))
            {
                selected.insert(term, interfaces.clone());
            }
        }
        ensure!(
            selected_by_name.is_empty() || !selected.is_empty(),
            "selected port owner lost during cable specialization"
        );
        cx = updated.with_selected_pools(selected);
        &mode_design
    } else {
        blocks
    };
    let coupled_route = paired_stock_route && fixed_stock.is_some();
    let first_clean_routes = objectives.is_empty()
        && !stock_search
        && scoped.scoped.is_empty()
        && scoped.scoped_domains.is_empty()
        && crate::verilog_route_choice::standalone_required_routes(&scoped.root);
    let ranked_rack_routes = strict
        && !stock_search
        && crate::verilog_placement_choice::ranks_rack_and_fixed_routes(objectives)
        && scoped.scoped.iter().all(|clause| {
            let property = clause.obligation.property;
            !crate::verilog_placement_choice::rack_unit_input(property)
                && !crate::verilog_fixed_routes::relevant(property)
        })
        && crate::verilog_route_choice::has_permitted_routes(&scoped.root);
    let rack_route_geometry = if ranked_rack_routes || (ranked_rack_ports && port_wiring.is_some())
    {
        crate::verilog_placement_choice::route_rack_geometry(
            &scoped.root,
            &cx,
            |target| {
                build::constraints::resolve(&cx, target)?
                    .filter(|found| found.tail.is_empty())
                    .map(|found| found.chain)
                    .with_context(|| format!("rack-unit target {target} is not a placed cell"))
            },
            |term| Ok(cx.get::<build::parts::Bound>(term)?.as_ref().clone()),
            |_| Ok(None),
            &rack_pool_ports,
        )?
    } else {
        None
    };
    let rack_route_product = ranked_rack_routes && rack_route_geometry.is_some();
    let scoped_route_plan = if !required_stock {
        crate::verilog_route_choice::scoped_route_search_plan(&cx, scoped)?
    } else {
        Default::default()
    };
    let has_route_choices = crate::verilog_route_choice::has_route_choice_clauses(scoped);
    let fixed_route_search = (required_stock && stock_search)
        || !scoped_route_plan.independent.is_empty()
        || scoped_route_plan.variant_folded
        || has_route_choices;
    cx = cx
        .with_scoped_route_search(scoped_route_plan.independent)
        .with_variant_route_fold(scoped_route_plan.variant_folded);
    if coupled_route {
        ensure!(
            stock_search,
            build::specialize::stock_search_refusal(instances)
        );
    }
    let ranked_rack = (stock_search && has_rack_objective)
        || ranked_rack_ports
        || rack_route_product
        || has_rack_objective
        || crate::verilog_placement_choice::ranks_rack_choices(objectives);
    let (rack_selection, mut folded_picks) = if ranked_rack_ports {
        (rack_pool_selection, rack_pool_folded_picks)
    } else {
        let mut found = crate::verilog_placement_choice::scoped_rack_search(&cx, scoped)?;
        if let Some(crate::verilog_placement_choice::ScopedRackSelection::Folded {
            representative,
            ..
        }) = &mut found
        {
            representative.source_documents = scoped.root.source_documents.clone();
        }
        (found, Vec::new())
    };
    let coupled_rack = stock_search && (has_rack_objective || rack_selection.is_some());
    if !cx.has_selected_pools()
        && has_pools
        && !has_connector_on_pool
        && multi_pools
        && (rack_selection.is_some() || fixed_route_search || stock_search)
    {
        return Err(uncomposed::refusal(
            instances,
            build::model_checks::LADDER_PORTS,
            "step 6",
        ));
    }
    if stock_search && has_stock_objective && has_rack_objective && objectives.len() == 2 {
        ensure!(
            coupled_rack && rack_selection.is_some(),
            build::specialize::stock_search_refusal(instances)
        );
    }
    let placement_choices = if let Some(selection) = &rack_selection {
        if !ranked_rack_ports {
            match selection {
                crate::verilog_placement_choice::ScopedRackSelection::Flat(constraints) => {
                    crate::verilog_placement_choice::select(constraints)?;
                }
                crate::verilog_placement_choice::ScopedRackSelection::Folded {
                    representative,
                    slots,
                } => {
                    folded_picks =
                        crate::verilog_placement_choice::select_folded(representative, slots)?;
                }
            }
        }
        crate::verilog_placement_choice::observed_choices()
    } else {
        Vec::new()
    };
    if rack_route_product {
        crate::verilog_route_choice::select_by_kind(&scoped.root, |target| {
            let Some(path) = build::constraints::resolve(&cx, target)?
                .filter(|resolved| resolved.tail.is_empty())
            else {
                return Ok(None);
            };
            let term = build::constraints::term_of(cx.ids(), &path.chain);
            let bound = cx.get::<build::parts::Bound>(term)?;
            Ok(build::parts::bound_of(&bound).map(|bound| bound.specification.kind))
        })?;
    }
    if let Some(geometry) = &rack_route_geometry {
        let rack_constraints = rack_selection.as_ref().map_or(
            &scoped.root,
            crate::verilog_placement_choice::ScopedRackSelection::representative,
        );
        if passive_rejection.is_none() {
            if let Some(rejection) =
                geometry.capacity_rejection(&placement_choices, rack_constraints)?
            {
                return Err(rejection);
            }
        }
    }
    let mut after_ports_and_rack = false;
    let lower = || -> Result<CandidateInstallation> {
        after_ports_and_rack = true;
        if let Some(error) = passive_rejection {
            let mut cx = cx
                .with_placement_choices(&placement_choices)
                .with_folded_placements(&folded_picks);
            if scoped_route_plan.variant_folded {
                cx = cx.with_variant_route_fold(true);
            }
            if fixed_route_search {
                build::fixed_routes_terms::select_routes_only(&cx)?;
            }
            build::uncomposed::pre_mode_checks(
                &cx,
                project,
                scoped,
                instances,
                !placement_choices.is_empty() || !folded_picks.is_empty(),
                coupled_route || fixed_route_search,
            )?;
            if stock_search
                && stock_mode_inputs.is_none()
                && error.is::<crate::verilog_constraints::ConstraintRejection>()
            {
                crate::verilog_link_requests::record_stock_route_rejection(&error);
            }
            return Err(error);
        }
        let mut has_pin_clause = |target: &str| -> Result<bool> {
            if crate::verilog_placement_choice::has_pin_clause_for_owner(
                &scoped.root.obligations,
                target,
            ) {
                return Ok(true);
            }
            let has_scoped_pins = scoped
                .scoped
                .iter()
                .any(|e| build::port_pools::named_pin(e.obligation.property, e.obligation.kind));
            if !has_scoped_pins {
                return Ok(false);
            }
            let target_chain = build::constraints::resolve(&cx, target)?
                .filter(|found| found.tail.is_empty())
                .map(|found| found.chain)
                .unwrap_or_default();
            for e in &scoped.scoped {
                if !build::port_pools::named_pin(e.obligation.property, e.obligation.kind) {
                    continue;
                }
                let fabric_verilog::constraints::ClauseTarget::Name(rel) = &e.obligation.target
                else {
                    return Ok(true);
                };
                let clause_term = fabric_model::normalized::TermKey(e.term);
                let clause_name = cx.ids().name(clause_term);
                let same_or_derived = |term| {
                    term == clause_term
                        || build::specialize::is_derived_block(clause_name, cx.ids().name(term))
                };
                if let Some((rel_owner, _)) = rel.rsplit_once('/') {
                    for idx in 0..target_chain.len() {
                        let anc = if idx == 0 {
                            cx.ids().root()
                        } else {
                            cx.ids()
                                .child(target_chain[idx - 1].0, target_chain[idx - 1].1)
                        };
                        if same_or_derived(anc) {
                            if let Some(found) =
                                build::constraints::resolve_from(&cx, anc, rel_owner)?
                            {
                                if found.tail.is_empty() && found.chain == target_chain[idx..] {
                                    return Ok(true);
                                }
                            }
                        }
                    }
                } else if let Some(&(p, c)) = target_chain.last() {
                    let own = cx.ids().child(p, c);
                    if same_or_derived(own) {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        };
        let faces_buf;
        let (faces, prove_faces) = if let Some(geometry) = &rack_route_geometry {
            (geometry.moving_faces(), rack_route_product)
        } else if let Some(crate::verilog_placement_choice::ScopedRackSelection::Flat(
            rack_constraints,
        )) = &rack_selection
        {
            faces_buf = crate::verilog_placement_choice::moving_reach_faces(
                rack_constraints,
                &crate::verilog_fixed_routes::required_pins(&scoped.root),
                &cx,
                |target| {
                    build::constraints::resolve(&cx, target)?
                        .filter(|found| found.tail.is_empty())
                        .map(|found| found.chain)
                        .with_context(|| format!("rack-unit target {target} is not a placed cell"))
                },
                |term| Ok(cx.get::<build::parts::Bound>(term)?.as_ref().clone()),
                &selected_port_choices,
                &mut has_pin_clause,
                || uncomposed::refusal(instances, build::model_checks::LADDER_PORTS, "step 6"),
                || uncomposed::refusal(instances, build::model_checks::LADDER_RACK_U, "step 6"),
            )?;
            (faces_buf.as_slice(), false)
        } else if let Some(crate::verilog_placement_choice::ScopedRackSelection::Folded {
            representative,
            slots,
        }) = &rack_selection
        {
            faces_buf = crate::verilog_placement_choice::folded_moving_reach_faces(
                slots,
                representative,
                &crate::verilog_fixed_routes::required_pins(&scoped.root),
                &cx,
                |target| {
                    build::constraints::resolve(&cx, target)?
                        .filter(|found| found.tail.is_empty())
                        .map(|found| found.chain)
                        .with_context(|| format!("rack-unit target {target} is not a placed cell"))
                },
                |term| Ok(cx.get::<build::parts::Bound>(term)?.as_ref().clone()),
                &selected_port_choices,
                &mut has_pin_clause,
                || uncomposed::refusal(instances, build::model_checks::LADDER_PORTS, "step 6"),
                || uncomposed::refusal(instances, build::model_checks::LADDER_RACK_U, "step 6"),
            )?;
            (faces_buf.as_slice(), false)
        } else {
            (&[][..], false)
        };
        let mut cx = cx
            .with_placement_choices(&placement_choices)
            .with_folded_placements(&folded_picks)
            .with_ranked_route_faces(faces)
            .with_prove_ranked_route_faces(prove_faces);
        if scoped_passive_defaults.is_some() {
            cx = cx.with_proved_scoped_passive_modes();
        }
        let coupled_stock_route_cells = stock_search && named_stock_product_routes;
        let record_routes_before_rack = fixed_route_search
            && !rack_route_product
            && !matches!(
                rack_selection,
                Some(crate::verilog_placement_choice::ScopedRackSelection::Folded { .. })
            )
            && (paired_stock_route
                || coupled_stock_route_cells
                || has_mode_objective
                || has_port_objective
                || stock_mode_inputs.is_some()
                || ranked_rack_routes);
        if record_routes_before_rack {
            build::fixed_routes_terms::select_routes_only(&cx)?;
        }
        let model = match build::term_lower(&cx) {
            Ok(model) => model,
            Err(error) => {
                if let Some(observation) = selected_port_observation.clone() {
                    crate::verilog_constraints::observe_port_choices(observation);
                } else if !crate::build::uncomposed::is_uncomposed(&error)
                    && (error
                        .downcast_ref::<crate::verilog_constraints::ConstraintRejection>()
                        .is_some()
                        || error
                            .downcast_ref::<fabric_verilog::constraints::MissingRequiredTarget>()
                            .is_some())
                {
                    crate::verilog_constraints::observe_port_choices(Default::default());
                }
                return Err(crate::verilog_diagnostics::with_rack_placement(
                    &cx,
                    project,
                    rack_selection
                        .as_ref()
                        .map(crate::verilog_placement_choice::ScopedRackSelection::representative),
                    error,
                ));
            }
        };
        fabric_model::stage_timing::mark("lower_term_track");
        if let Some((target, _)) = &scoped_request_stock {
            ensure!(
                scoped_request::positioned_ends(&model, target)?,
                build::specialize::stock_search_refusal(instances)
            );
        }
        if coupled_route || fixed_route_search {
            let choices = crate::verilog_route_choice::observed_choices();
            let saved = build::fixed_routes_terms::stored_findings(&model)?
                .context("route choices have no realized route assignments")?;
            ensure!(
                !choices.is_empty()
                    && choices.iter().all(|choice| saved
                        .assignments
                        .iter()
                        .any(|assignment| assignment.cable_id == choice.target
                            && assignment.pathway_segments == choice.segments)),
                "route choices differ from the realized assignments"
            );
        }
        if scoped_rooted_hard_modes {
            ensure!(
                build::scoped::net_bindings::uniform_wiring(&model),
                "rooted hard cable modes have placement-specific wiring"
            );
        }
        let plane_members =
            crate::verilog_isolation::plane_members::prepare(authored.0, authored.1, &model)?;
        let mode_proof = if let Some(choices) = &block_modes {
            if scoped_rooted_hard_modes {
                let build::passive_requirements::BlockChoices::Shared { modes, .. } = choices
                else {
                    unreachable!("a rooted hard mode has an exact placed selection");
                };
                Some(uncomposed::ModeProof::RootedHard(modes))
            } else {
                Some(uncomposed::ModeProof::RankedBlock(choices))
            }
        } else if let Some(scope) = ranked_stock_scope
            .as_ref()
            .filter(|scope| !scope.owners.is_empty() || scope.has_root_net_sets)
        {
            Some(uncomposed::ModeProof::RankedStock(&chosen_modes, scope))
        } else if ranked_passive {
            Some(uncomposed::ModeProof::RankedPassive(
                &chosen_modes,
                ranked_root_modes.as_ref(),
            ))
        } else if let Some(choices) = &scoped_passive_defaults {
            Some(uncomposed::ModeProof::UnrankedPassive(choices))
        } else if unranked_passive {
            Some(uncomposed::ModeProof::UnrankedPassive(&chosen_modes))
        } else if filled_cable_modes {
            (!chosen_modes.modes.is_empty() || !chosen_modes.defaults.is_empty()).then_some(
                uncomposed::ModeProof::ConstraintModes(&chosen_modes, &mode_bases),
            )
        } else {
            (!chosen_modes.modes.is_empty())
                .then_some(uncomposed::ModeProof::RankedPorts(&chosen_modes))
        };
        let mut checks = uncomposed::checks_for_model(
            &cx,
            project,
            scoped,
            &model,
            instances,
            mode,
            true,
            true,
            coupled_route || fixed_route_search,
            scoped_request_stock
                .as_ref()
                .map(|(target, _)| target.as_str()),
            mode_proof,
            plane_members.as_ref(),
        )?;
        if let Some(optical) = &ranked_stock_optical {
            ensure!(
                checks.optical_budgets == optical.budgets,
                "ranked stock optical assessment differs from the realized path"
            );
        }
        cx.finish_topology_checks();
        let mut assessments = match &block_modes {
            Some(choices) => choices.assessments(&model)?,
            None => chosen_modes.assessments,
        };
        if let Some(bw) = &checks.bandwidth_resolved {
            if !bw.cable_overrides.is_empty() || !bw.hop_cable_overrides.is_empty() {
                let root = cx.ids().root();
                let mut root_overrides: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                let mut non_root_suffixes: Vec<(String, String)> = Vec::new();
                if bw.hop_cable_overrides.is_empty() {
                    for &(owner, ref chain) in bw.cable_overrides.keys() {
                        let rel = build::wiring::render_chain(&cx, owner, chain);
                        if owner == root {
                            root_overrides.insert(rel);
                        } else {
                            let slash_rel = format!("/{rel}");
                            non_root_suffixes.push((rel, slash_rel));
                        }
                    }
                }
                let mut changed = false;
                for a in &mut assessments {
                    if a.property != ConstraintProperty::PreferredMode {
                        continue;
                    }
                    if bw.hop_cable_overrides.is_empty()
                        && !root_overrides.contains(&a.cable)
                        && !non_root_suffixes
                            .iter()
                            .any(|(rel, slash_rel)| a.cable == *rel || a.cable.ends_with(slash_rel))
                    {
                        continue;
                    }
                    let Some(at) = build::constraints::resolve_from(&cx, root, &a.cable)? else {
                        continue;
                    };
                    if !at.tail.is_empty() {
                        continue;
                    }
                    let chain: Vec<_> = at.chain.iter().map(|&(_, c)| c).collect();
                    let terms = build::wiring::terms_along(&cx, root, &chain);
                    let Some(bw_mode) = bw.override_for(&terms, &chain) else {
                        continue;
                    };
                    let matching_ob = scoped
                        .root
                        .obligations
                        .iter()
                        .find(|o| {
                            o.property == ConstraintProperty::PreferredMode
                                && o.target == a.target
                                && crate::verilog_route_choice::clause_sources([*o]) == a.sources
                        })
                        .cloned()
                        .or_else(|| {
                            scoped.scoped.iter().find_map(|c| {
                                if c.obligation.property == ConstraintProperty::PreferredMode {
                                    let mut cloned = c.obligation.clone();
                                    cloned.target = fabric_verilog::constraints::ClauseTarget::Name(
                                        a.target.clone(),
                                    );
                                    let ob = cloned.as_obligation().ok()?;
                                    (crate::verilog_route_choice::clause_sources([&ob])
                                        == a.sources)
                                        .then_some(ob)
                                } else {
                                    None
                                }
                            })
                        });
                    if let Some(ob) = matching_ob {
                        let updated = crate::verilog_constraints::assess_network_preference(
                            &ob, &a.cable, bw_mode,
                        )?;
                        if a.rank != updated.rank {
                            a.rank = updated.rank;
                            changed = true;
                        }
                    }
                }
                if changed {
                    build::passive_requirements::sort_assessments(&mut assessments);
                }
            }
        }
        let mut bindings = crate::build::term_build::term_bindings(&cx)?;
        let stock_mode_bindings = stock_mode_inputs
            .as_ref()
            .map(|stock| stock.retain(&mut bindings))
            .transpose()?;
        let model = checks.finish_endpoints_with_bindings(model, &bindings)?;
        let mut network_preferences = assessments;
        network_preferences.append(&mut checks.installed_stock_preferences);
        let mut choice_term_facts = crate::term_graph::TermGraphs::default();
        if specialized.is_some() {
            build::specialize::write_realized_requests(&cx, &model, &mut choice_term_facts)?;
        }
        let mut choice_assessments = BTreeMap::new();
        if let Some(wiring) = &port_wiring {
            choice_assessments.insert(
                build::port_pools::FACT.to_owned(),
                serde_json::to_value(wiring)?,
            );
        }
        {
            let retained = checks.retained_constraints(true);
            let placed_stock;
            let (source_blocks, source_clauses) = if scoped_stock.is_some() {
                let (declaring_blocks, declaring_clauses) = if passive_mode_scopes.is_empty() {
                    (blocks, scoped)
                } else {
                    stock_authorship
                };
                placed_stock = fabric_verilog::constraints::Evaluated {
                    root: authored.1.root.clone(),
                    ..declaring_clauses.clone()
                };
                (declaring_blocks, &placed_stock)
            } else if (block_modes.is_some() || mode_scoped.is_some() || rebound_ports.is_some())
                && passive_mode_scopes.is_empty()
                && specialized.is_none()
                && placed_constraints.is_none()
            {
                (blocks, scoped)
            } else {
                authored
            };
            let retained_buf = placed_from_ports.then_some(retained).flatten().map(|set| {
                let mut filtered = set.clone();
                filtered
                    .obligations
                    .retain(|clause| source_clauses.root.obligations.contains(clause));
                filtered
            });
            let retained = retained_buf.as_ref().or(retained);
            if !source_clauses.root.source_documents.is_empty() {
                let relative =
                    build::term_build::relative_evidence(&project.root, &blocks.evidence)?;
                let sources = build::term_build::sources(project, &blocks.evidence, &relative);
                let capture = build::scoped::evaluation_capture::from_evaluation(
                    source_blocks,
                    source_clauses,
                    retained,
                    plane_members.as_ref(),
                    passive_mode_scopes,
                )?;
                capture.validate(&sources)?;
                choice_assessments.insert(
                    build::scoped::evaluation_capture::FACT.to_owned(),
                    serde_json::to_value(capture)?,
                );
            }
        }
        if let Some(bindings_val) = stock_mode_bindings {
            choice_assessments.insert(
                stock_modes::FACT.to_owned(),
                serde_json::to_value(bindings_val)?,
            );
        }
        if let Some((_, alternatives)) = &scoped_request_stock {
            let references = stock_modes::retain_alternatives(alternatives, &mut bindings)?;
            choice_assessments.insert(
                scoped_request::FACT.to_owned(),
                serde_json::to_value(references)?,
            );
        }
        if let Some(alternatives) = &fixed_stock {
            let references = stock_modes::retain_alternatives(alternatives, &mut bindings)?;
            choice_assessments.insert(
                fixed_stock::FACT.to_owned(),
                serde_json::to_value(references)?,
            );
        }
        if let Some(alternatives) = &alternative_stocks {
            let references = stock_modes::retain_alternatives(alternatives, &mut bindings)?;
            choice_assessments.insert(
                crate::model_store::STOCK_ALTERNATIVE_BINDINGS_FACT.to_owned(),
                serde_json::to_value(references)?,
            );
        }
        build::scoped::net_bindings::write(&cx, scoped, &model, &mut choice_term_facts)?;
        let structure = build::term_build::ResolvedStructure {
            authored_clauses: build::term_build::authored_clauses(&spec_cx, authored.1)?,
            blocks: blocks.clone(),
            constraints: scoped.clone(),
            cable_modes: cx
                .ids()
                .keys()
                .filter_map(|term| {
                    Some((
                        cx.ids().name(term).to_owned(),
                        cx.required_cable_mode(term)?.to_owned(),
                    ))
                })
                .collect(),
            pools: cx.installed_pool_terminals(),
        };
        Ok(CandidateInstallation {
            structure,
            model,
            checks,
            bindings,
            network_preferences,
            choice_assessments,
            choice_term_facts,
        })
    };
    use build::whole_model_checks::DomainMembershipError;
    let candidate = match lower() {
        Err(error) if error.is::<DomainMembershipError>() => {
            return Err(DomainMembershipError::restore(error));
        }
        candidate => candidate,
    };
    if !stock_search && rack_selection.is_none() {
        return candidate;
    }
    let refusal = || {
        if stock_search {
            crate::build::specialize::stock_search_refusal(instances)
        } else {
            uncomposed::refusal(instances, build::model_checks::LADDER_RACK_U, "step 6")
        }
    };
    let mut candidate = candidate.map_err(|failure| {
        if !stock_search {
            return failure;
        }
        if let Some(optical) = &ranked_stock_optical {
            use crate::verilog_constraints::ConstraintRejection;
            if let Err(expected) = crate::verilog_optical::enforce(&optical.budgets) {
                if expected
                    .downcast_ref::<ConstraintRejection>()
                    .zip(failure.downcast_ref::<ConstraintRejection>())
                    .is_some_and(|(expected, actual)| expected == actual)
                {
                    crate::verilog_link_requests::record_stock_route_rejection(&failure);
                }
            }
        }
        if ranked_stock_scope
            .as_ref()
            .is_some_and(|scope| scope.proves_hop_rejection(&failure))
        {
            crate::verilog_link_requests::record_stock_route_rejection(&failure);
        }
        let rejected_rack_choice = rack_selection.is_some()
            && (failure.is::<crate::verilog_constraints::ConstraintRejection>()
                || failure.is::<fabric_verilog::constraints::MissingRequiredTarget>());
        let rejected_stock_choice =
            stock_search && crate::verilog_link_requests::proved_stock_rejection(&failure);
        if coupled_rack
            && rejected_rack_choice
            && (failure
                .downcast_ref::<crate::verilog_constraints::ConstraintRejection>()
                .is_some_and(|rejection| {
                    rejection.0.diagnostics.iter().any(|diagnostic| {
                        diagnostic.rack_placement.is_some()
                            || diagnostic.obligations.iter().any(|obligation| {
                                matches!(
                                    obligation.property.as_str(),
                                    "RT_ALLOWED_RACK_U" | "RT_RACK_U"
                                )
                            })
                    })
                })
                || (after_ports_and_rack
                    && !rejected_stock_choice
                    && failure.to_string().starts_with("physical reach ")))
        {
            crate::verilog_link_requests::record_exact_rack_rejection(&failure);
            return failure;
        }
        if rejected_stock_choice {
            return failure;
        }
        let is_stock_or_fixed_route_rejection = failure
            .downcast_ref::<crate::verilog_constraints::ConstraintRejection>()
            .is_some_and(|rejection| {
                let text = rejection.to_string();
                text.starts_with("physical route ")
                    || text.contains(" is outside allowed stock set ")
                    || rejection.0.diagnostics.iter().any(|d| {
                        d.obligations
                            .iter()
                            .any(|o| o.property == "RT_ALLOWED_CABLE_STOCK")
                    })
            });
        if (fixed_route_search
            || paired_stock_route
            || is_stock_or_fixed_route_rejection
            || (after_ports_and_rack
                && port_wiring.is_some()
                && stock_mode_inputs.is_none()
                && !failure.to_string().starts_with("physical reach ")))
            && failure.is::<crate::verilog_constraints::ConstraintRejection>()
        {
            crate::verilog_link_requests::record_stock_route_rejection(&failure);
            return failure;
        }
        if failure.is::<uncomposed::Uncomposed>()
            || crate::verilog_resolution::is_budget_stop(&failure)
            || failure.is::<fabric_verilog::watchdog::WatchdogExpired>()
            || failure.is::<fabric_verilog::elaborate::ToolchainError>()
        {
            return failure;
        }
        failure.context(uncomposed::Uncomposed::new(refusal().to_string()))
    })?;
    let empty = fabric_model::latency::LatencyBounds::none(Default::default());
    let latency = candidate.checks.latency_bounds.as_ref().unwrap_or(&empty);
    let warnings = crate::verilog_resolution::constraint_warnings_of(
        &candidate.checks.optical_budgets,
        latency,
    );
    let isolation_findings = candidate
        .checks
        .isolation_constraints
        .as_ref()
        .map_or(0, |evidence| evidence.findings.len());
    let accepts_warnings = !strict
        && (ranked_rack
            || rack_selection.is_some()
            || first_clean_routes
            || stock_policy.ranked() && stock_choice.active
            || stock_choice.first_clean);
    ensure!(warnings == 0 || accepts_warnings, refusal());
    if stock_policy.ranked() && stock_choice.active {
        candidate
            .network_preferences
            .extend(stock_choice.preferences);
        build::passive_requirements::sort_assessments(&mut candidate.network_preferences);
        crate::verilog_link_requests::record_exact_stock_acceptance(true);
    } else if stock_choice.first_clean {
        crate::verilog_link_requests::record_exact_stock_acceptance(
            !objectives.is_empty() || warnings != 0 || isolation_findings != 0,
        );
    }
    Ok(candidate)
}
