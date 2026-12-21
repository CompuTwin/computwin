mod fixed_route_stock;
pub(super) mod installation;
mod rack_face_report;

use super::resolution_ranks;
use super::{LocalCell, TermBindings};
use crate::build::fixed_routes_terms::{self, StoredPositions};
use crate::build::routes::{expand_cable_routes, ModelSource};
use crate::build::scoped::evaluation_capture::Capture;
use crate::build::wiring::{lane_path, render_chain, Pinned, Step};
use crate::verilog::BoundComponents;
use crate::verilog_constraints::PortChoice;
use crate::verilog_fixed_routes as fixed;
use crate::verilog_placement_choice as rack_choice;
use crate::verilog_route_choice as choice;
use anyhow::{ensure, Context, Result};
use fabric_model::{
    connector_id::ConnectorId,
    normalized::{Model, Table, TermKey},
    FabricDef,
};
use fabric_verilog::constraints::{ConstraintProperty, ConstraintSet};
use fabric_verilog::specification::{BoundSpecification, ComponentKind};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

pub(super) struct RankedReach {
    cables: FabricDef,
    geometry: FabricDef,
    positioned_by: HashMap<ConnectorId, BTreeSet<String>>,
    constraints: ConstraintSet,
}

pub(super) struct RackReachReplay {
    reach: RankedReach,
    port_slots: usize,
    slot_connectors: Vec<(usize, usize)>,
    authored_face_ports: BTreeSet<String>,
    bound_faces: BTreeSet<String>,
    stock_lengths: Option<(Vec<BTreeMap<String, f64>>, Vec<Option<[usize; 2]>>, usize)>,
}

impl RackReachReplay {
    pub(super) fn rejection(
        &mut self,
        ports: &[PortChoice],
        placements: &[rack_choice::PlacementChoice],
        routes: &[choice::RouteChoice],
        stock_ordinal: usize,
        stock_slots: &[crate::verilog_link_requests::Slot<'_>],
    ) -> Result<Option<anyhow::Error>> {
        if !self.slot_connectors.is_empty() {
            ensure!(
                ports.len() == self.port_slots,
                "rack reach candidate omits a port slot"
            );
            for &(slot_idx, conn_idx) in &self.slot_connectors {
                let port = &ports[slot_idx];
                let name = format!(
                    "{}/{}",
                    port.owner,
                    fabric_verilog::identity::escape(&port.terminal)
                );
                if self.authored_face_ports.contains(&name) {
                    ensure!(
                        self.bound_faces.contains(&name),
                        "ranked pool terminal {name} has no proved rack face"
                    );
                } else {
                    ensure!(
                        !self.reach.geometry.port_faces.contains_key(&name),
                        "ranked pool terminal {name} has unexpected rack face"
                    );
                }
                self.reach.cables.connectors[conn_idx].bind_port = Some(name);
            }
        }
        for assignment in &mut self.reach.cables.cable_route_assignments {
            if let Ok(index) = routes.binary_search_by(|pick| pick.target.cmp(&assignment.cable_id))
            {
                assignment
                    .pathway_segments
                    .clone_from(&routes[index].segments);
            }
        }
        if let Some((lengths_by_slot, ends_by_slot, stocks)) = &self.stock_lengths {
            ensure!(
                stock_ordinal < *stocks,
                "persisted rack reach candidate exceeds authored stock choices"
            );
            let picks = crate::verilog_link_requests::stock_picks(stock_slots, stock_ordinal)?;
            for (index, ends) in ends_by_slot.iter().enumerate() {
                if let Some(ends) = ends {
                    let length = Some(lengths_by_slot[index][picks[index]]);
                    for end in ends {
                        self.reach.cables.connectors[*end].length_m = length;
                    }
                }
            }
        }
        if !self.reach.cables.cable_route_assignments.is_empty() {
            if let Err(error) =
                fixed::assess_assigned_routes(&self.reach.constraints, &self.reach.cables)
            {
                return Ok(Some(error));
            }
        }
        self.reach.rejection(placements)
    }
}

pub(super) struct RackPortReplay {
    rack: rack_choice::RouteRackGeometry,
    reach: RankedReach,
    port_slots: usize,
    // Each positioned pool slot in canonical slot order: (slot_idx, connector_idx).
    slot_connectors: Vec<(usize, usize)>,
    authored_face_ports: BTreeSet<String>,
    bound_faces: BTreeSet<String>,
    pub(super) proved_report_faces: bool,
}

impl RackPortReplay {
    fn with_reach(
        model: &Model,
        bindings: &TermBindings,
        ports: &[PortChoice],
        rack: rack_choice::RouteRackGeometry,
        reach: RankedReach,
        check_report: bool,
    ) -> Result<Self> {
        let (slot_connectors, authored_face_ports, bound_faces) =
            installation::collect_selected_port_connectors(
                model,
                bindings,
                ports,
                &reach.cables,
                &reach.geometry,
            )?;
        let proved_report_faces =
            check_report && rack_face_report::covers(model, bindings, &reach)?;
        Ok(Self {
            rack,
            reach,
            port_slots: ports.len(),
            slot_connectors,
            authored_face_ports,
            bound_faces,
            proved_report_faces,
        })
    }

    pub(super) fn rejection(
        &mut self,
        ports: &[PortChoice],
        placements: &[rack_choice::PlacementChoice],
        constraints: &ConstraintSet,
    ) -> Result<Option<crate::build::port_pools::PortRackRejection>> {
        if let Some(rejection) = self.rack.rejection(placements, constraints)? {
            return Ok(Some(crate::build::port_pools::PortRackRejection::Rack(
                rejection,
            )));
        }
        if !self.slot_connectors.is_empty() {
            ensure!(
                ports.len() == self.port_slots,
                "rack and port candidate omits a slot"
            );
            for &(slot_idx, conn_idx) in &self.slot_connectors {
                let port = &ports[slot_idx];
                let name = format!(
                    "{}/{}",
                    port.owner,
                    fabric_verilog::identity::escape(&port.terminal)
                );
                if self.authored_face_ports.contains(&name) {
                    ensure!(
                        self.bound_faces.contains(&name),
                        "ranked pool terminal {name} has no proved rack face"
                    );
                } else {
                    ensure!(
                        !self.reach.geometry.port_faces.contains_key(&name),
                        "ranked pool terminal {name} has unexpected rack face"
                    );
                }
                self.reach.cables.connectors[conn_idx].bind_port = Some(name);
            }
        }
        Ok(self
            .reach
            .rejection(placements)?
            .map(crate::build::port_pools::PortRackRejection::Reach))
    }
}

impl RankedReach {
    fn rejection(
        &mut self,
        choices: &[rack_choice::PlacementChoice],
    ) -> Result<Option<anyhow::Error>> {
        for choice in choices {
            if let Some(placement) = self.geometry.device_rack_placements.get_mut(&choice.target) {
                placement.start_u = choice.start_u.try_into()?;
            }
        }
        Ok(fixed::straight_line_reach(
            &self.constraints,
            &self.cables,
            &self.positioned_by,
            &self.geometry,
        )
        .err())
    }
}

impl RackReachReplay {
    pub(super) fn from_model(
        capture: &Capture,
        saved_rack_constraints: &ConstraintSet,
        selected_ports: &[PortChoice],
        (model, bindings): (&Model, &TermBindings),
        stock_slots: &[crate::verilog_link_requests::Slot<'_>],
        folded_moving_only: bool,
        query_fact: impl Fn(&str) -> Result<Option<String>>,
    ) -> Result<Option<RackReachReplay>> {
        if capture.has_scoped_route_search() || capture.has_scoped_fixed_route_clauses() {
            return Ok(None);
        }
        let Some(stored) = fixed_routes_terms::stored_findings(model)? else {
            return Ok(None);
        };
        let mut constraints = capture.root_constraints().clone();
        let replaced_rack_targets: BTreeSet<&str> = saved_rack_constraints
            .obligations
            .iter()
            .filter(|clause| rack_choice::rack_unit_input(clause.property))
            .map(|clause| clause.target.as_str())
            .collect();
        let mut remaining_saved: Vec<_> = saved_rack_constraints
            .obligations
            .iter()
            .filter(|clause| rack_choice::rack_unit_input(clause.property))
            .cloned()
            .collect();
        constraints.obligations.retain(|clause| {
            if !rack_choice::rack_unit_input(clause.property) {
                return true;
            }
            if let Some(pos) = remaining_saved.iter().position(|saved| {
                saved.target == clause.target
                    && saved.kind == clause.kind
                    && saved.property == clause.property
                    && saved.value == clause.value
            }) {
                remaining_saved.remove(pos);
                true
            } else {
                !replaced_rack_targets.contains(clause.target.as_str())
            }
        });
        constraints.obligations.extend(remaining_saved);

        let scoped_ports =
            if selected_ports.is_empty() && !capture.has_root_preferred_pin_selectors() {
                capture.port_constraints(|| Ok(model.clone()), None, false, false)?
            } else {
                None
            };
        let has_pin_clause = |target: &str| -> Result<bool> {
            if rack_choice::has_pin_clause_for_owner(&constraints.obligations, target) {
                return Ok(true);
            }
            if capture.has_root_preferred_pin_selectors() {
                return Ok(true);
            }
            if let Some(port_cs) = &scoped_ports {
                return Ok(rack_choice::has_pin_clause_for_owner(
                    &port_cs.obligations,
                    target,
                ));
            }
            Ok(capture.has_scoped_pin_bindings())
        };
        let required = fixed::required_pins(&constraints);
        let mut resolver = super::ModelResolver::new(model);
        let resolve = |target: &str| Ok(resolver.resolve_instance(target)?.chain);
        let binding = |term| installation::optional_binding(model, bindings, term);
        let faces = if folded_moving_only {
            rack_choice::moving_reach_faces_for_moving(
                &constraints,
                &required,
                model,
                resolve,
                binding,
                selected_ports,
                has_pin_clause,
                || anyhow::anyhow!("rack reach replay has an unresolved moving port pool"),
                || anyhow::anyhow!("rack reach replay has unsupported non-leaf moving geometry"),
            )?
        } else {
            rack_choice::moving_reach_faces(
                &constraints,
                &required,
                model,
                resolve,
                binding,
                selected_ports,
                has_pin_clause,
                || anyhow::anyhow!("rack reach replay has an unresolved moving port pool"),
                || anyhow::anyhow!("rack reach replay has unsupported non-leaf moving geometry"),
            )?
        };

        let (components, chains, connected_faces) =
            installation::operands(model, bindings, &stored, &constraints, &faces)?;
        if chains.is_empty() {
            return Ok(None);
        }
        let routes = expand_cable_routes(model, model, &chains)?;
        let (geometry, clauses) = installation::cable_geometry(model, capture, &routes)?;
        let (physical, positioned_by) =
            installation::positioned(model, &stored, &constraints, &components, routes)?;
        let constraints =
            fixed_routes_terms::with_geometry_clauses(&constraints, clauses)?.into_owned();
        if !connected_faces.is_empty() {
            let connector_faces: Vec<_> = connected_faces
                .iter()
                .filter(|(face, _)| {
                    physical
                        .connectors
                        .iter()
                        .any(|c| c.bind_port.as_deref() == Some(face.as_str()))
                })
                .cloned()
                .collect();
            fixed_routes_terms::verify_ranked_face_geometry(
                Some(&geometry),
                &connector_faces,
                &constraints,
            )?;
        }
        installation::verify_connector_port_faces(model, bindings, &physical, &geometry)?;

        let mut stock_lengths = None;
        if stock_slots.iter().any(|slot| slot.allowed.len() > 1) {
            let stock_refs_json: Option<String> = {
                match query_fact(crate::build::passive_requirements::stock_modes::FACT)? {
                    Some(v) => Some(v),
                    None => match query_fact(fixed_routes_terms::stock::FACT)? {
                        Some(v) => Some(v),
                        None => query_fact(super::STOCK_ALTERNATIVE_BINDINGS_FACT)?,
                    },
                }
            };
            if let Some(refs_json) = stock_refs_json {
                let refs = serde_json::from_str::<
                    crate::build::passive_requirements::stock_modes::References,
                >(&refs_json)?
                .by_request(stock_slots)?;
                let mut slot_lengths = Vec::with_capacity(stock_slots.len());
                let mut slot_ends = Vec::with_capacity(stock_slots.len());
                for slot in stock_slots {
                    let mut ends =
                        physical.connectors.iter().enumerate().filter(|(_, end)| {
                            end.authored_cable_id.as_deref() == Some(&slot.target)
                        });
                    if let (Some((first, _)), Some((last, _)), None) =
                        (ends.next(), ends.next(), ends.next())
                    {
                        if let Some(choices) = refs.get(&slot.target).filter(|c| c.len() > 1) {
                            let mut by_id = BTreeMap::new();
                            for (id, binding) in choices {
                                let bound = crate::verilog_persistence::bound_from_tables(
                                    &bindings.specifications,
                                    &bindings.bindings,
                                    binding,
                                )?;
                                if let Some(length) =
                                    crate::verilog_cable_rows::cable_length(&slot.target, &bound)?.0
                                {
                                    by_id.insert(id.clone(), length.meters());
                                }
                            }
                            if by_id.len() == choices.len() {
                                slot_lengths.push(by_id);
                                slot_ends.push(Some([first, last]));
                                continue;
                            }
                        }
                    } else if slot.allowed.len() > 1
                        && physical
                            .connectors
                            .iter()
                            .any(|end| end.authored_cable_id.as_deref() == Some(&slot.target))
                    {
                        return Ok(None);
                    }
                    slot_lengths.push(BTreeMap::new());
                    slot_ends.push(None);
                }
                if slot_ends.iter().any(Option::is_some) {
                    let stocks = crate::verilog_link_requests::candidate_count(stock_slots)?;
                    stock_lengths = Some((slot_lengths, slot_ends, stocks));
                }
            } else if stock_slots.iter().any(|slot| {
                slot.allowed.len() > 1
                    && physical
                        .connectors
                        .iter()
                        .any(|end| end.authored_cable_id.as_deref() == Some(&slot.target))
            }) {
                return Ok(None);
            }
        }

        let (slot_connectors, authored_face_ports, bound_faces) =
            installation::collect_selected_port_connectors(
                model,
                bindings,
                selected_ports,
                &physical,
                &geometry,
            )?;

        Ok(Some(RackReachReplay {
            reach: RankedReach {
                cables: physical,
                geometry,
                positioned_by,
                constraints,
            },
            port_slots: selected_ports.len(),
            slot_connectors,
            authored_face_ports,
            bound_faces,
            stock_lengths,
        }))
    }
}
