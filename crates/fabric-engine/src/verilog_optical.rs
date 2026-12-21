//! The optical loss budget of every fiber link (RT-ARCH-817).
//!
//! A link runs between two device terminals over cables and passive parts. Its loss is the sum of
//! each cable's length times its attenuation, rounded up to the next millidecibel per cable, and
//! of each passive crossing (its mated pairs at the connector loss of the face, plus the internal
//! loss). Its length is the sum of the cables' own `length` facts, never a routed length. Both are
//! compared with the smaller budget and the smaller reach of the two ends' modes. The mating at an
//! optic is part of the optic's own specification and is not counted.
//!
//! Three states: within budget, over budget (the stated terms alone exceed a limit, whatever the
//! unstated terms are), and unknown (not over, and at least one term unstated). Unknown is never a
//! pass and never an error by itself. Links with the same ends, parts and cable lengths share one
//! row, a path class.
//!
//! Beside the loss, two more things decide whether a link works (RT-ARCH-817, "Fiber type, grade
//! and polarity"). The fiber: every cable and passive part on the path is the type both end optics
//! require, and the length is judged against the reach of the *worst grade* on the path. And the
//! polarity: the position maps of the components, composed as positions along the same route walk,
//! carry each transmit position of one end onto a receive position of the other, lane for lane, in
//! both directions. Each of the two is its own three-state verdict beside the loss verdict
//! (`state`): matched or correct, a finding (mismatch, wrong), or unknown when something it needs
//! is unstated. Unknown is never a pass and never an error by itself. The polarity verdict is part
//! of the class key: two links of one path whose verdicts differ are two rows.
//!
//! The walk is the engine's one route validation (`PhysicalRouteProjection`); this module only
//! reads its steps. The result is recomputed from the model on reload.
use crate::{
    verilog::BoundComponents,
    verilog_constraints::{ConfiguredCable, ConstraintRejection},
};
use anyhow::{Context, Result};
use fabric_model::{
    connector_geometry::ConnectorSpec,
    optical::{
        ConstraintMode, FiberGrade, FiberMismatch, FiberState, FiberType, LinkState,
        OpticalBudgets, OpticalClass, OpticalContribution, OpticalEnd, OpticalStep,
        OpticalUnstated, PolarityState, PolarityStepMap, PolarityWalk, StepKind,
    },
    polarity::{self, FaceAdapter, FiberMap},
};
use fabric_verilog::specification::{
    ComponentSpecification, PanelFaceAdapter, PanelFiber, PanelSpecification, Quantity, Reach,
    Scalar,
};
use std::collections::{BTreeMap, HashMap};

/// Nanometers in a kilometer.
const NM_PER_KM: u128 = 1_000_000_000_000;

/// One end of a link, borrowed from the bound components.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct EndKey<'a> {
    pub(crate) specification: &'a str,
    pub(crate) mode: &'a str,
}

/// One part along a link, borrowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct StepKey<'a> {
    pub(crate) kind: StepKind,
    pub(crate) specification: &'a str,
    pub(crate) length_nm: Option<u64>,
    pub(crate) front: &'a str,
    pub(crate) back: &'a str,
}

/// The mode a terminal ends a link on when it cannot be told.
pub(crate) const UNSELECTED_MODE: &str = "<unselected>";

/// The specification of a part the model does not bind (an end or a cable with no component):
/// it states no facts, so every term it owns is unstated.
pub(crate) const UNBOUND: &str = "<unbound>";

pub(crate) struct Tally<'a> {
    pub(crate) links: u64,
    /// The least `(source, destination)` of the class, the worst link when every margin is equal.
    pub(crate) first: (&'a str, &'a str),
    /// How the positions of that link compose, when its polarity is known.
    pub(crate) walk: Option<PolarityWalk>,
}

/// One step of a link with the facts its position map needs, in the direction of the walk.
#[derive(Clone, Copy)]
pub(crate) enum HopFacts<'a> {
    Cable {
        specification: Option<&'a ComponentSpecification>,
        entry: &'a str,
        exit: &'a str,
        lane_in: u32,
        lane_out: u32,
        lane_evidenced: bool,
    },
    Panel {
        specification: Option<&'a ComponentSpecification>,
        front: &'a str,
        back: &'a str,
        front_lane: u32,
        back_lane: u32,
        /// The link crosses from the front face to the back face.
        forward: bool,
    },
}

impl<'a> HopFacts<'a> {
    /// The same step walked the other way.
    pub(crate) fn flipped(self) -> Self {
        match self {
            Self::Cable {
                specification,
                entry,
                exit,
                lane_in,
                lane_out,
                lane_evidenced,
            } => Self::Cable {
                specification,
                entry: exit,
                exit: entry,
                lane_in: lane_out,
                lane_out: lane_in,
                lane_evidenced,
            },
            Self::Panel {
                specification,
                front,
                back,
                front_lane,
                back_lane,
                forward,
            } => Self::Panel {
                specification,
                front,
                back,
                front_lane,
                back_lane,
                forward: !forward,
            },
        }
    }
}

/// What a passive part states about its position maps: the adapter at each face and the map
/// inside. An adapter of one mated pair has one adapter, and nothing inside to cross.
#[derive(Clone, Copy, Default)]
struct PanelMaps {
    front: Option<FaceAdapter>,
    back: Option<FaceAdapter>,
    map: Option<FiberMap>,
}

fn panel_maps(panel: Option<&PanelSpecification>) -> PanelMaps {
    let Some(panel) = panel else {
        return PanelMaps::default();
    };
    match panel.face_adapter {
        Some(PanelFaceAdapter::One(adapter)) => PanelMaps {
            front: Some(adapter),
            back: Some(FaceAdapter::KeyUpKeyDown),
            map: Some(FiberMap::Straight),
        },
        Some(PanelFaceAdapter::Sides(sides)) => PanelMaps {
            front: sides.front,
            back: sides.back,
            map: panel.fiber_map,
        },
        None if panel.mated_pairs == Some(1) => PanelMaps {
            front: None,
            back: Some(FaceAdapter::KeyUpKeyDown),
            map: Some(FiberMap::Straight),
        },
        None => PanelMaps {
            front: None,
            back: None,
            map: panel.fiber_map,
        },
    }
}

/// The fiber a cable or passive part states it holds.
#[derive(Clone, Copy)]
enum Held {
    Unstated,
    /// An adapter that states it holds none inside.
    NoFiber,
    Fiber(FiberType, Option<FiberGrade>),
}

fn held(kind: StepKind, specification: Option<&ComponentSpecification>) -> Held {
    let Some(specification) = specification else {
        return Held::Unstated;
    };
    match kind {
        StepKind::Cable => specification
            .cable
            .as_ref()
            .and_then(|cable| cable.fiber)
            .map_or(Held::Unstated, |f| Held::Fiber(f.fiber_type, f.grade)),
        StepKind::Panel => match specification.panel.as_ref().and_then(|panel| panel.fiber) {
            None => Held::Unstated,
            Some(PanelFiber::None(_)) => Held::NoFiber,
            Some(PanelFiber::Inside(f)) => Held::Fiber(f.fiber_type, f.grade),
        },
    }
}

/// How a step states its position map, as the designer wrote it.
fn map_text(facts: &HopFacts<'_>) -> (String, String) {
    let adapter = |adapter: Option<FaceAdapter>| adapter.map_or("unstated", FaceAdapter::as_str);
    match facts {
        HopFacts::Cable { specification, .. } => (
            specification
                .map(|s| s.id.clone())
                .unwrap_or_else(|| UNBOUND.to_owned()),
            specification
                .and_then(|s| s.cable.as_ref())
                .and_then(|cable| cable.polarity)
                .map_or("unstated", polarity::polarity_name)
                .to_owned(),
        ),
        HopFacts::Panel { specification, .. } => {
            let maps = panel_maps(specification.and_then(|s| s.panel.as_ref()));
            (
                specification
                    .map(|s| s.id.clone())
                    .unwrap_or_else(|| UNBOUND.to_owned()),
                format!(
                    "front {}, fiber_map {}, back {}",
                    adapter(maps.front),
                    maps.map.map_or("unstated", FiberMap::as_str),
                    adapter(maps.back)
                ),
            )
        }
    }
}

/// The stated whole-number value of a loss quantity; an explicit unknown is unstated.
fn literal(quantity: &Option<Quantity>) -> Option<u64> {
    match quantity.as_ref().map(|q| &q.value) {
        Some(Scalar::Literal { literal }) => Some(*literal),
        _ => None,
    }
}

/// The stated length of a reach quantity, in nanometers.
fn length_nm(quantity: &Quantity) -> Option<u64> {
    let unit = quantity.unit.length_unit()?;
    let Scalar::Literal { literal } = quantity.value else {
        return None;
    };
    fabric_model::Length::from_whole(literal, unit).map(|length| length.nm())
}

/// Cable loss, rounded up to the next millidecibel so a budget check never rounds in a link's
/// favour.
fn cable_loss_mdb(length_nm: u64, attenuation_mdb_per_km: u64) -> Result<u64> {
    let product = u128::from(length_nm) * u128::from(attenuation_mdb_per_km);
    u64::try_from(product.div_ceil(NM_PER_KM)).context("cable loss overflows")
}

/// The device and mode a link ends on at `port`; an end that is not a terminal of a bound
/// component is unbound and states nothing.
pub(crate) fn end_of<'a>(
    components: &'a BoundComponents,
    configurations: &BTreeMap<String, ConfiguredCable>,
    cables: &[&str],
    port: &'a str,
) -> EndKey<'a> {
    let unbound = EndKey {
        specification: UNBOUND,
        mode: UNSELECTED_MODE,
    };
    let Some((owner, terminal)) = port.rsplit_once('/') else {
        return unbound;
    };
    let Some(bound) = components.get(owner) else {
        return unbound;
    };
    let Ok(id) = fabric_verilog::identity::unescape(terminal) else {
        return unbound;
    };
    let Some(terminal) = bound.specification.terminals.iter().find(|t| t.id == id) else {
        return unbound;
    };
    let mode = if let [only] = terminal.modes.as_slice() {
        only.as_str()
    } else {
        // Several modes: the link's own configured mode, when one of them.
        let chosen: Vec<&str> = terminal
            .modes
            .iter()
            .map(String::as_str)
            .filter(|mode| {
                cables.iter().any(|cable| {
                    configurations
                        .get(*cable)
                        .is_some_and(|configured| configured.mode == *mode)
                })
            })
            .collect();
        if let [only] = chosen.as_slice() {
            only
        } else {
            UNSELECTED_MODE
        }
    };
    EndKey {
        specification: bound.specification.id.as_str(),
        mode,
    }
}

/// The polarity verdict of one link whose steps are `facts`, in the direction of its class.
/// The walk carries no step maps yet. `profiles` are the connector profiles by connector type.
pub(crate) fn polarity_of<'a>(
    profiles: &BTreeMap<String, ConnectorSpec>,
    facts: &[HopFacts<'a>],
    lane_known: bool,
) -> (PolarityState, Option<PolarityWalk>) {
    let unknown = (PolarityState::Unknown, None);
    if !lane_known {
        return unknown;
    }
    let Some(HopFacts::Cable {
        entry: start,
        lane_in: start_lane,
        ..
    }) = facts.first().copied()
    else {
        return unknown;
    };
    let (Some(start), start_lane) = (profiles.get(start), start_lane as usize) else {
        return unknown;
    };
    let mut hops = Vec::with_capacity(facts.len());
    for fact in facts {
        match *fact {
            HopFacts::Cable {
                specification,
                entry,
                exit,
                lane_in,
                lane_out,
                ..
            } => {
                let (Some(entry), Some(exit)) = (profiles.get(entry), profiles.get(exit)) else {
                    return unknown;
                };
                hops.push(polarity::Hop::Cable {
                    polarity: specification
                        .and_then(|s| s.cable.as_ref())
                        .and_then(|cable| cable.polarity),
                    entry,
                    exit,
                    lane_in: lane_in as usize,
                    lane_out: lane_out as usize,
                });
            }
            HopFacts::Panel {
                specification,
                front,
                back,
                front_lane,
                back_lane,
                forward,
            } => {
                let (Some(front), Some(back)) = (profiles.get(front), profiles.get(back)) else {
                    return unknown;
                };
                let maps = panel_maps(specification.and_then(|s| s.panel.as_ref()));
                hops.push(if forward {
                    polarity::Hop::Panel {
                        entry: front,
                        exit: back,
                        lane_in: front_lane as usize,
                        lane_out: back_lane as usize,
                        adapter_in: maps.front,
                        adapter_out: maps.back,
                        map: maps.map,
                    }
                } else {
                    polarity::Hop::Panel {
                        entry: back,
                        exit: front,
                        lane_in: back_lane as usize,
                        lane_out: front_lane as usize,
                        adapter_in: maps.back,
                        adapter_out: maps.front,
                        map: maps.map,
                    }
                });
            }
        }
    }
    match polarity::trace(start, start_lane, &hops) {
        Err(_) => unknown,
        Ok(walk) if walk.fault.is_some() => (PolarityState::Wrong, Some(walk)),
        Ok(walk) => (PolarityState::Correct, Some(walk)),
    }
}

/// The maps each step states, beside the walk of the positions.
pub(crate) fn with_maps(mut walk: PolarityWalk, facts: &[HopFacts<'_>]) -> PolarityWalk {
    walk.maps = facts
        .iter()
        .enumerate()
        .map(|(step, fact)| {
            let (component, map) = map_text(fact);
            PolarityStepMap {
                step,
                component,
                map,
            }
        })
        .collect();
    walk
}

/// The result for one class from the stated facts of its parts.
pub(crate) fn assess(
    specifications: &HashMap<&str, &ComponentSpecification>,
    pair_losses: &HashMap<&str, Option<u64>>,
    from: EndKey<'_>,
    to: EndKey<'_>,
    steps: &[StepKey<'_>],
    polarity: PolarityState,
    tally: Tally<'_>,
) -> Result<OpticalClass> {
    let mut contributions = Vec::new();
    let mut unstated = Vec::new();
    // The fiber and polarity terms: listed beside the loss terms, but they make `fiber` or
    // `polarity` unknown and leave `state` the loss and reach verdict.
    let mut extra: Vec<OpticalUnstated> = Vec::new();
    let mut loss: u64 = 0;
    let mut length: u64 = 0;
    let spec = |id: &str| -> Option<&ComponentSpecification> { specifications.get(id).copied() };
    for (index, step) in steps.iter().enumerate() {
        let specification = spec(step.specification);
        let part = step.specification.to_owned();
        let mut add = |term: &str, connector: Option<&str>, value: u64| -> Result<()> {
            loss = loss.checked_add(value).context("optical loss overflows")?;
            contributions.push(OpticalContribution {
                step: index,
                component: part.clone(),
                term: term.to_owned(),
                connector: connector.map(str::to_owned),
                loss_mdb: value,
            });
            Ok(())
        };
        let mut missing = |term: &str, connector: Option<&str>| {
            unstated.push(OpticalUnstated {
                component: step.specification.to_owned(),
                step: Some(index),
                term: term.to_owned(),
                connector: connector.map(str::to_owned),
            });
        };
        match step.kind {
            StepKind::Cable => {
                if let Some(nm) = step.length_nm {
                    length = length.checked_add(nm).context("optical length overflows")?;
                } else {
                    missing("length", None);
                }
                let attenuation = specification
                    .and_then(|specification| specification.cable.as_ref())
                    .and_then(|cable| literal(&cable.attenuation));
                match (step.length_nm, attenuation) {
                    (Some(nm), Some(att)) => add("attenuation", None, cable_loss_mdb(nm, att)?)?,
                    (_, None) => missing("attenuation", None),
                    (None, Some(_)) => {}
                }
            }
            StepKind::Panel => {
                let panel = specification.and_then(|specification| specification.panel.as_ref());
                let pairs = panel.and_then(|panel| panel.mated_pairs);
                let pair = |connector: &str| pair_losses.get(connector).copied().flatten();
                match pairs {
                    None => missing("mated_pairs", None),
                    Some(1) if step.front == step.back => match pair(step.front) {
                        Some(value) => add("mated_pair", Some(step.front), value)?,
                        None => missing("mated_pair_loss", Some(step.front)),
                    },
                    Some(1) => missing(
                        "mated_pair_loss",
                        Some(&format!("{} / {}", step.front, step.back)),
                    ),
                    Some(_) => {
                        for (term, connector) in [
                            ("front_mated_pair", step.front),
                            ("back_mated_pair", step.back),
                        ] {
                            match pair(connector) {
                                Some(value) => add(term, Some(connector), value)?,
                                None => missing("mated_pair_loss", Some(connector)),
                            }
                        }
                    }
                }
                match panel.and_then(|panel| literal(&panel.internal_loss)) {
                    Some(value) => add("internal_loss", None, value)?,
                    None => missing("internal_loss", None),
                }
            }
        }
    }
    // The fiber of the path (RT-ARCH-817): the type each end requires, the type and grade each
    // cable and passive part holds. A stated type that differs from a stated end is a mismatch;
    // an unstated one makes the link unknown, never matched.
    let end_modes = [from, to].map(|end| {
        let label = format!("{} mode {}", end.specification, end.mode);
        let mode = spec(end.specification)
            .and_then(|specification| specification.modes.iter().find(|mode| mode.id == end.mode));
        (label, mode)
    });
    let mut mismatches: Vec<FiberMismatch> = Vec::new();
    let mut fiber_unknown = false;
    let end_types: Vec<(&str, FiberType)> = end_modes
        .iter()
        .filter_map(|(label, mode)| Some((label.as_str(), mode.and_then(|mode| mode.fiber_type)?)))
        .collect();
    for (label, mode) in &end_modes {
        if mode.and_then(|mode| mode.fiber_type).is_none() {
            fiber_unknown = true;
            extra.push(OpticalUnstated {
                component: label.clone(),
                step: None,
                term: "fiber_type".to_owned(),
                connector: None,
            });
        }
    }
    if let [(first, expected), (second, found)] = end_types[..] {
        if expected != found {
            mismatches.push(FiberMismatch {
                component: second.to_owned(),
                step: None,
                found,
                against: first.to_owned(),
                expected,
            });
        }
    }
    let mut grades: Vec<FiberGrade> = Vec::new();
    let mut grade_missing: Vec<usize> = Vec::new();
    let mut component_unstated = false;
    for (index, step) in steps.iter().enumerate() {
        match held(step.kind, spec(step.specification)) {
            Held::Unstated => {
                fiber_unknown = true;
                component_unstated = true;
                extra.push(OpticalUnstated {
                    component: step.specification.to_owned(),
                    step: Some(index),
                    term: "fiber".to_owned(),
                    connector: None,
                });
            }
            Held::NoFiber => {}
            Held::Fiber(fiber_type, grade) => {
                match grade {
                    Some(grade) => grades.push(grade),
                    None => grade_missing.push(index),
                }
                for (label, expected) in &end_types {
                    if fiber_type != *expected {
                        mismatches.push(FiberMismatch {
                            component: step.specification.to_owned(),
                            step: Some(index),
                            found: fiber_type,
                            against: (*label).to_owned(),
                            expected: *expected,
                        });
                    }
                }
            }
        }
    }
    // The reach is judged on the lowest grade on the path, when every part states its grade.
    let worst_grade = (mismatches.is_empty() && !component_unstated && grade_missing.is_empty())
        .then(|| grades.iter().min().copied())
        .flatten();
    let fiber = if !mismatches.is_empty() {
        FiberState::Mismatch
    } else if fiber_unknown {
        FiberState::Unknown
    } else {
        FiberState::Matched
    };
    // The position maps of the path (RT-ARCH-817).
    let polarity_terms_before = extra.len();
    for (index, step) in steps.iter().enumerate() {
        let specification = spec(step.specification);
        let mut missing = |term: &str| {
            extra.push(OpticalUnstated {
                component: step.specification.to_owned(),
                step: Some(index),
                term: term.to_owned(),
                connector: None,
            });
        };
        match step.kind {
            StepKind::Cable => {
                if specification
                    .and_then(|s| s.cable.as_ref())
                    .and_then(|cable| cable.polarity)
                    .is_none()
                {
                    missing("polarity");
                }
            }
            StepKind::Panel => {
                let maps = panel_maps(specification.and_then(|s| s.panel.as_ref()));
                if maps.front.is_none() || maps.back.is_none() {
                    missing("face_adapter");
                }
                if maps.map.is_none() {
                    missing("fiber_map");
                }
            }
        }
    }
    if polarity == PolarityState::Unknown && extra.len() == polarity_terms_before {
        // Every map is stated, yet a face names no lane of its connector.
        extra.push(OpticalUnstated {
            component: format!("{} mode {}", from.specification, from.mode),
            step: None,
            term: "lane".to_owned(),
            connector: None,
        });
    }
    // The ends: the smaller stated limit decides over budget; both must state it to be within.
    let mut budget: Option<u64> = None;
    let mut reach: Option<u64> = None;
    for (component, mode) in &end_modes {
        let stated_budget = mode.and_then(|mode| literal(&mode.max_channel_insertion_loss));
        let stated_reach = match mode.and_then(|mode| mode.reach.as_ref()) {
            Some(Reach::Single(quantity)) => length_nm(quantity),
            Some(Reach::ByGrade(by_grade)) => match worst_grade {
                Some(grade) => {
                    let stated = by_grade.by_grade.get(&grade).and_then(length_nm);
                    if stated.is_none() {
                        unstated.push(OpticalUnstated {
                            component: component.clone(),
                            step: None,
                            term: format!("reach_{}", grade.as_str()),
                            connector: None,
                        });
                    }
                    stated
                }
                None => {
                    // The worst grade is not known: say which part leaves it open.
                    for &index in &grade_missing {
                        extra.push(OpticalUnstated {
                            component: steps[index].specification.to_owned(),
                            step: Some(index),
                            term: "grade".to_owned(),
                            connector: None,
                        });
                    }
                    // The reach of this end is unknown, which is a loss and reach term.
                    unstated.push(OpticalUnstated {
                        component: component.clone(),
                        step: None,
                        term: "reach".to_owned(),
                        connector: None,
                    });
                    None
                }
            },
            None => None,
        };
        let has_by_grade = matches!(
            mode.and_then(|mode| mode.reach.as_ref()),
            Some(Reach::ByGrade(_))
        );
        for (term, value, slot) in [
            ("max_channel_insertion_loss", stated_budget, &mut budget),
            ("reach", stated_reach, &mut reach),
        ] {
            match value {
                Some(value) => *slot = Some(slot.map_or(value, |old| old.min(value))),
                // A by-grade reach that is unknown is named above, with its grade or part.
                None if has_by_grade && term == "reach" => {}
                None => unstated.push(OpticalUnstated {
                    component: component.clone(),
                    step: None,
                    term: term.to_owned(),
                    connector: None,
                }),
            }
        }
    }
    let over =
        budget.is_some_and(|budget| loss > budget) || reach.is_some_and(|reach| length > reach);
    let state = if over {
        LinkState::OverBudget
    } else if unstated.is_empty() {
        LinkState::WithinBudget
    } else {
        LinkState::Unknown
    };
    let margin = |limit: Option<u64>, used: u64| -> Result<Option<i64>> {
        if state == LinkState::Unknown {
            return Ok(None);
        }
        limit
            .map(|limit| {
                i64::try_from(i128::from(limit) - i128::from(used)).context("margin overflows")
            })
            .transpose()
    };
    Ok(OpticalClass {
        from: OpticalEnd {
            specification: from.specification.to_owned(),
            mode: from.mode.to_owned(),
        },
        to: OpticalEnd {
            specification: to.specification.to_owned(),
            mode: to.mode.to_owned(),
        },
        path: steps
            .iter()
            .map(|step| OpticalStep {
                kind: step.kind,
                specification: step.specification.to_owned(),
                length_nm: step.length_nm,
                front_connector: (step.kind == StepKind::Panel).then(|| step.front.to_owned()),
                back_connector: (step.kind == StepKind::Panel).then(|| step.back.to_owned()),
            })
            .collect(),
        links: tally.links,
        state,
        loss_mdb: loss,
        length_nm: length,
        budget_mdb: budget,
        reach_nm: reach,
        margin_mdb: margin(budget, loss)?,
        reach_margin_nm: margin(reach, length)?,
        contributions,
        unstated: {
            unstated.extend(extra);
            unstated
        },
        worst_link: format!("{} -> {}", tally.first.0, tally.first.1),
        fiber,
        fiber_mismatches: mismatches,
        worst_grade,
        polarity,
        polarity_walk: tally.walk,
    })
}

/// A port carries an explicit lane number when it belongs to a fitted
/// transceiver partition that names lanes rather than whole link faces.
pub(crate) fn endpoint_lane_evidenced(spec: &ComponentSpecification, pin: u32) -> bool {
    let Some(terminal) = spec.terminals.get(pin as usize) else {
        return false;
    };
    spec.transceivers.iter().any(|optic| {
        spec.port_capacity_partitions
            .iter()
            .find(|part| part.id == optic.partition)
            .is_some_and(|partition| {
                partition
                    .slices
                    .iter()
                    .any(|slice| slice.terminal == terminal.id)
                    && !spec.lane_groups.is_empty()
                    && !crate::verilog_lanes::partition_is_links(spec, partition)
            })
    })
}

/// `strict` fails the build when a link is over budget or over reach, has a fiber type mismatch,
/// or has a wrong polarity; `warn` leaves the classes recorded as the warning. A link that is
/// unknown never fails and never passes (RT-ARCH-817).
pub(crate) fn enforce(budgets: &OpticalBudgets) -> Result<()> {
    if budgets.constraints != ConstraintMode::Strict {
        return Ok(());
    }
    let mut findings = budgets.findings().flat_map(OpticalClass::finding_messages);
    let Some(mut message) = findings.next() else {
        return Ok(());
    };
    let more = findings.count();
    if more > 0 {
        message.push_str(&format!(" (and {more} more optical finding(s))"));
    }
    message.push_str("; build with --constraints warn to record it as a warning instead");
    Err(ConstraintRejection::new(message).into())
}

#[cfg(test)]
mod tests {
    use super::cable_loss_mdb;

    #[test]
    fn a_cable_loss_rounds_up_to_the_next_millidecibel() {
        // 1 m at 400 mdB/km is 0.4 mdB: one, never zero.
        assert_eq!(cable_loss_mdb(1_000_000_000, 400).unwrap(), 1);
        // Exact products are not rounded up.
        assert_eq!(cable_loss_mdb(1_000_000_000_000, 400).unwrap(), 400);
        assert_eq!(cable_loss_mdb(2_500_000_000_000, 400).unwrap(), 1_000);
        // One nanometer over an exact product costs one more.
        assert_eq!(cable_loss_mdb(1_000_000_000_001, 400).unwrap(), 401);
        // Zero length or zero attenuation costs nothing.
        assert_eq!(cable_loss_mdb(0, 400).unwrap(), 0);
        assert_eq!(cable_loss_mdb(5_000_000_000, 0).unwrap(), 0);
        // No overflow at the extremes of the whole-number facts.
        assert!(cable_loss_mdb(u64::MAX, u64::MAX).is_err());
        assert!(cable_loss_mdb(u64::MAX, 1_000).is_ok());
    }
}
