//! Recompute geometry and optical assessments for complete scalar stock routes.
use crate::build::{
    port_pools::CableChoices,
    routes::{cable_placement_at, CableTypeRow, CableTypes, LinkLength, PanelWires},
    wiring::{self, LanePath, Pinned, Step, WireSource},
    LocalCell,
};
use crate::verilog_optical::{self as optical, HopFacts, StepKey, Tally};
use anyhow::{ensure, Context, Result};
use fabric_model::{
    breakout::CheckedConnectorCatalog,
    normalized::{Model, TermKey},
    optical::{ConstraintMode, OpticalBudgets, OpticalClass, OpticalStep, StepKind},
    path_order::compare_paths,
    CableMedium, Length,
};
use fabric_verilog::specification::{BoundSpecification, ComponentKind};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

struct Segment {
    chain: Vec<LocalCell>,
    name: String,
    cable_type: Arc<CableTypeRow>,
}

pub(crate) struct LengthAssessment {
    pub(crate) budgets: OpticalBudgets,
    routes: Vec<RouteGeometry>,
}

struct RouteGeometry {
    ends: (String, String),
    segments: Vec<Segment>,
    medium: CableMedium,
}

impl LengthAssessment {
    pub(crate) fn verify_geometry(&self, model: &Model) -> Result<()> {
        let wires = PanelWires::new(model);
        for route in &self.routes {
            route.verify(&wires, model)?;
        }
        Ok(())
    }
}

impl RouteGeometry {
    fn verify(&self, wires: &PanelWires<'_>, model: &Model) -> Result<()> {
        for expected in &self.segments {
            let placed = cable_placement_at(model, &expected.chain)?;
            let ty = placed.cable_type;
            let expected_type = &expected.cable_type;
            ensure!(
                placed.path == expected.name
                    && ty.medium == self.medium
                    && ty.length_nm == expected_type.length_nm
                    && ty.length_unknown == expected_type.length_unknown
                    && ty.positions == expected_type.positions
                    && ty.lane_positions == expected_type.lane_positions
                    && ty.polarity == expected_type.polarity
                    && ty.terminals == expected_type.terminals
                    && ty.ends == expected_type.ends
                    && ty.lane_map == expected_type.lane_map
                    && ty.binary_map == expected_type.binary_map
                    && placed
                        .connectors
                        .iter()
                        .zip(&expected_type.ends)
                        .all(|(end, expected)| end.connector_type == expected.connector),
                "saved cable geometry differs from ranked stock evidence for {}",
                expected.name
            );
        }
        let route = wires
            .closed_link_between(&self.ends.0, &self.ends.1)?
            .context("saved ranked stock has no complete physical path")?;
        let total = self
            .segments
            .iter()
            .filter_map(|segment| segment.cable_type.length_nm)
            .try_fold(Length::ZERO, |sum, length| {
                sum.checked_add(length)
                    .context("stock route length exceeds native range")
            })?;
        let unknown: Vec<_> = self
            .segments
            .iter()
            .filter(|segment| segment.cable_type.length_nm.is_none())
            .map(|segment| {
                (
                    segment.name.clone(),
                    segment.cable_type.length_unknown.clone(),
                )
            })
            .collect();
        let length_matches = if unknown.is_empty() {
            route.length == LinkLength::Authored(total)
        } else {
            matches!(route.length, LinkLength::Unknown(_))
        };
        ensure!(
            route
                .segments
                .iter()
                .eq(self.segments.iter().map(|s| &s.name))
                && route.medium == Some(self.medium)
                && route.strands == u32::from(self.segments[0].cable_type.lane_positions)
                && route.unknown_segments == unknown
                && length_matches,
            "saved stock cable route differs from the physical route proof"
        );
        Ok(())
    }
}

pub(super) fn assess<'a>(
    source: &impl WireSource,
    paths: impl Iterator<Item = (&'a LanePath, u64)>,
    mode: ConstraintMode,
    catalog: &CheckedConnectorCatalog,
    choices: &CableChoices,
    bound_of: &mut impl FnMut(TermKey, &[LocalCell]) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<LengthAssessment>> {
    let mut rows = Vec::with_capacity(paths.size_hint().0);
    let mut routes = Vec::with_capacity(paths.size_hint().0);
    for (path, links) in paths {
        let Some((class, route)) = assess_path(source, path, links, catalog, choices, bound_of)?
        else {
            return Ok(None);
        };
        // Choose the same first placed witness as the independent optical collector.
        if let Some(class) = class {
            rows.push((class, route.ends.clone()));
        }
        routes.push(route);
    }
    rows.sort_unstable_by(|(a, first), (b, second)| {
        compare_classes(a, b).then_with(|| first.cmp(second))
    });
    let mut classes: Vec<OpticalClass> = Vec::new();
    for (class, _) in rows {
        if let Some(previous) = classes
            .last_mut()
            .filter(|previous| compare_classes(previous, &class).is_eq())
        {
            previous.links = previous
                .links
                .checked_add(class.links)
                .context("stock optical link count overflow")?;
        } else {
            classes.push(class);
        }
    }
    Ok(Some(LengthAssessment {
        budgets: OpticalBudgets {
            constraints: mode,
            classes,
        },
        routes,
    }))
}

fn compare_classes(a: &OpticalClass, b: &OpticalClass) -> std::cmp::Ordering {
    fn step_key(step: &OpticalStep) -> StepKey<'_> {
        StepKey {
            kind: step.kind,
            specification: &step.specification,
            length_nm: step.length_nm,
            front: step.front_connector.as_deref().unwrap_or_default(),
            back: step.back_connector.as_deref().unwrap_or_default(),
        }
    }
    a.from
        .cmp(&b.from)
        .then_with(|| a.to.cmp(&b.to))
        .then_with(|| a.path.iter().map(step_key).cmp(b.path.iter().map(step_key)))
        .then_with(|| a.polarity.cmp(&b.polarity))
}

fn assess_path(
    source: &impl WireSource,
    path: &LanePath,
    links: u64,
    catalog: &CheckedConnectorCatalog,
    choices: &CableChoices,
    bound_of: &mut impl FnMut(TermKey, &[LocalCell]) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<(Option<OpticalClass>, RouteGeometry)>> {
    let root = source.root();
    let mut parts = BTreeMap::new();
    let mut racks = BTreeSet::new();
    let mut load = |chain: &[LocalCell]| -> Result<Option<String>> {
        let terms = wiring::terms_along(source, root, chain);
        for (depth, &term) in terms[..terms.len() - 1].iter().enumerate() {
            if racks.insert(term) && source.kind(term)? == Some(ComponentKind::Rack) {
                let rack =
                    bound_of(term, &chain[..depth])?.context("bound rack has no specification")?;
                // A measured minimum rack reach changes feasibility separately
                // from the optical budget. It is outside this length proof.
                if crate::verilog_placement::rack_envelope_of("stock path rack", &rack)?.is_some() {
                    return Ok(None);
                }
            }
        }
        let at = *terms.last().expect("a stock path part");
        let Some(part) = bound_of(at, chain)? else {
            return Ok(None);
        };
        let name = wiring::render_chain(source, root, chain);
        parts.insert(name.clone(), part);
        Ok(Some(name))
    };
    if load(&path.start.chain)?.is_none() || load(&path.end.chain)?.is_none() {
        return Ok(None);
    }
    let mut names = Vec::with_capacity(path.steps.len());
    for step in &path.steps {
        let chain = match step {
            Step::Segment { cable, .. } => cable,
            Step::Crossing { panel, .. } => panel,
        };
        let Some(name) = load(chain)? else {
            return Ok(None);
        };
        names.push(name);
    }
    let at_end =
        |pin: &Pinned| &parts[&wiring::render_chain(source, root, &pin.chain)].specification;
    let start_evidenced = optical::endpoint_lane_evidenced(at_end(&path.start), path.start.pin.0);
    let end_evidenced = optical::endpoint_lane_evidenced(at_end(&path.end), path.end.pin.0);
    let mut cable_types = BTreeMap::new();
    for (step, name) in path.steps.iter().zip(&names) {
        if matches!(step, Step::Segment { .. }) {
            cable_types.insert(name, CableTypes::from_bound(&parts[name], catalog, name)?);
        }
    }
    let mut connectors = Vec::with_capacity(path.steps.len());
    let mut steps = Vec::with_capacity(path.steps.len());
    let mut facts = Vec::with_capacity(path.steps.len());
    let mut cables = Vec::new();
    let mut segments = Vec::new();
    let mut shape = None;
    for (step, name) in path.steps.iter().zip(&names) {
        let part = &parts[name];
        let spec = &part.specification;
        let (pin_in, pin_out) = match step {
            Step::Segment { from, to, .. } | Step::Crossing { from, to, .. } => (from.0, to.0),
        };
        let Some(from) = spec.terminals.get(pin_in as usize) else {
            return Ok(None);
        };
        let Some(to) = spec.terminals.get(pin_out as usize) else {
            return Ok(None);
        };
        let (Some(entry), Some(exit)) = (from.connector.as_deref(), to.connector.as_deref()) else {
            return Ok(None);
        };
        connectors.push((entry, exit));
        match step {
            Step::Segment { cable, .. } => {
                let cable_type = &cable_types[name];
                if cable_type.harness.is_some()
                    || *shape.get_or_insert((cable_type.medium, cable_type.lane_positions))
                        != (cable_type.medium, cable_type.lane_positions)
                {
                    return Ok(None);
                }
                let lane = |pin| {
                    cable_type
                        .ends
                        .iter()
                        .find_map(|end| end.pins.iter().position(|held| *held == pin))
                        .map(|index| index as u32)
                        .context("stock cable step has no lane on its face")
                };
                cables.push(name.as_str());
                segments.push(Segment {
                    chain: cable.clone(),
                    name: name.clone(),
                    cable_type: Arc::clone(cable_type),
                });
                steps.push(StepKey {
                    kind: StepKind::Cable,
                    specification: &spec.id,
                    length_nm: cable_type.length_nm.map(Length::nm),
                    front: "",
                    back: "",
                });
                facts.push(HopFacts::Cable {
                    specification: Some(spec),
                    entry,
                    exit,
                    lane_in: lane(pin_in)?,
                    lane_out: lane(pin_out)?,
                    lane_evidenced: start_evidenced,
                });
            }
            Step::Crossing { .. } => {
                let Some(panel) = &spec.panel else {
                    return Ok(None);
                };
                let forward = panel.front.contains(&from.id) && panel.back.contains(&to.id);
                if !forward && !(panel.back.contains(&from.id) && panel.front.contains(&to.id)) {
                    return Ok(None);
                }
                let lane = |id: &str| {
                    crate::verilog_lanes::face_of(spec, id)
                        .and_then(|(_, lanes)| lanes.iter().position(|terminal| terminal == id))
                        .map_or(0, |index| index as u32)
                };
                let (front, back, front_lane, back_lane) = if forward {
                    (entry, exit, lane(&from.id), lane(&to.id))
                } else {
                    (exit, entry, lane(&to.id), lane(&from.id))
                };
                steps.push(StepKey {
                    kind: StepKind::Panel,
                    specification: &spec.id,
                    length_nm: None,
                    front,
                    back,
                });
                facts.push(HopFacts::Panel {
                    specification: Some(spec),
                    front,
                    back,
                    front_lane,
                    back_lane,
                    forward,
                });
            }
        }
    }
    if connectors.windows(2).any(|pair| pair[0].1 != pair[1].0) {
        return Ok(None);
    }
    let start = wiring::render_terminal(source, root, &path.start)?;
    let end = wiring::render_terminal(source, root, &path.end)?;
    for (pinned, expected) in [
        (&path.start, connectors[0].0),
        (&path.end, connectors.last().expect("a closed path").1),
    ] {
        let name = wiring::render_chain(source, root, &pinned.chain);
        if parts[&name]
            .specification
            .terminals
            .get(pinned.pin.0 as usize)
            .and_then(|terminal| terminal.connector.as_deref())
            != Some(expected)
        {
            return Ok(None);
        }
    }
    let ends = if path.steps.len() > 1 && compare_paths(&start, &end).is_gt() {
        segments.reverse();
        (end.as_str(), start.as_str())
    } else {
        (start.as_str(), end.as_str())
    };
    let (medium, _) = shape.context("a closed stock route has no cable")?;
    let route = RouteGeometry {
        ends: (ends.0.to_owned(), ends.1.to_owned()),
        segments,
        medium,
    };
    if medium == CableMedium::Copper {
        return Ok(Some((None, route)));
    }
    if connectors
        .iter()
        .any(|(entry, exit)| catalog.is_electrical(entry) || catalog.is_electrical(exit))
    {
        return Ok(None);
    }
    let known = |evidenced, connector| {
        evidenced
            || catalog
                .get(connector)
                .is_some_and(|profile| profile.active_pairs.len() == 1)
    };
    let lane_known = known(start_evidenced, connectors[0].0);
    if lane_known != known(end_evidenced, connectors.last().expect("a route").1) {
        // The old scalar proof only admitted common evidence on both ends.
        return Ok(None);
    }
    let from = optical::end_of(&parts, &choices.modes, &cables, &start);
    let to = optical::end_of(&parts, &choices.modes, &cables, &end);
    let reversed: Vec<_> = steps.iter().rev().copied().collect();
    let (from, to, steps) = if (to, from, &reversed) < (from, to, &steps) {
        facts.reverse();
        facts.iter_mut().for_each(|fact| *fact = fact.flipped());
        (to, from, reversed)
    } else {
        (from, to, steps)
    };
    let (polarity, walk) = optical::polarity_of(catalog.profiles(), &facts, lane_known);
    let specs: HashMap<_, _> = parts
        .values()
        .map(|part| (part.specification.id.as_str(), &part.specification))
        .collect();
    let pair_losses = catalog
        .authored()
        .iter()
        .map(|entry| {
            (
                entry.id.as_str(),
                entry
                    .mated_pair_loss
                    .as_ref()
                    .map(|value| value.millidecibels),
            )
        })
        .collect();
    let class = optical::assess(
        &specs,
        &pair_losses,
        from,
        to,
        &steps,
        polarity,
        Tally {
            links,
            first: ends,
            walk: walk.map(|walk| optical::with_maps(walk, &facts)),
        },
    )?;
    Ok(Some((Some(class), route)))
}
