//! Assess cable reach using authored geometry and compact term counts.

use crate::check_summary::{CableReachFacts, CableReachSummary, ComposedCableReach, LocatedReach};
use fabric_model::cable_geometry::{exact_authored_pair_length, ExactCableReach};
use fabric_model::cable_reach::{
    minimum_reach, two_ended_cables, AssemblyReach, CableReachError, CableReachIndex, ReachEnd,
};
use fabric_model::Length;
use fabric_model::{ConnectorDef, FabricDef};

// Preserve a visible, policy-deniable unassessed result at the 200 MW/2 GW
// structure scale instead of a full reach pass.
pub const MAX_ASSESSED_CABLES: usize = 100_000;

fn bounded_text(value: &str, max_chars: usize) -> String {
    let Some((end, _)) = value.char_indices().nth(max_chars) else {
        return value.to_owned();
    };
    format!("{}…", &value[..end])
}

/// The estimated number of physical cables: one per two connector ends, and every cable
/// assembly that has no member.
pub fn estimated_cable_count(connector_end_count: usize, strand_assembly_count: usize) -> usize {
    connector_end_count.div_ceil(2) + strand_assembly_count
}

/// The over-budget summary, when the estimated cables exceed the diagnostic budget.
pub fn over_budget(
    connector_end_count: usize,
    strand_assembly_count: usize,
) -> Option<CableReachSummary> {
    let estimated_cables = estimated_cable_count(connector_end_count, strand_assembly_count);
    (estimated_cables > MAX_ASSESSED_CABLES).then_some(CableReachSummary::OverBudget {
        connector_end_count,
        estimated_cables,
        budget: MAX_ASSESSED_CABLES,
    })
}

fn length_text(value: Option<Length>) -> String {
    value.map_or_else(|| "unknown".to_owned(), |length| length.to_string())
}

/// One physical cable or cable assembly under assessment.
struct Subject {
    /// Display noun and identity: `cable 'x'` or `cable assembly 'y'`.
    label: String,
    /// The single mate key of a two-ended cable, for an exact location.
    mate_key: Option<String>,
}

#[derive(Default)]
struct Tally {
    assessed: u64,
    under_reach: u64,
    unassessed: u64,
    exact_position_assessed: u64,
    rack_envelope_under_reach: u64,
    rack_envelope_bounded: u64,
    unknown_stock: u64,
    unknown_geometry: u64,
    contradicted_geometry: u64,
    first_contradicted: Option<String>,
    first_under_reach: Option<String>,
    first_unassessed: Option<String>,
    affected_mate_key: Option<Option<String>>,
}

impl Tally {
    fn affected(&mut self, subject: &Subject) {
        self.affected_mate_key
            .get_or_insert_with(|| subject.mate_key.clone());
    }

    /// A subject whose authored geometry contradicts itself: a failure.
    fn contradicted(&mut self, subject: &Subject, why: &str) {
        self.contradicted_geometry += 1;
        self.affected(subject);
        let label = bounded_text(&subject.label, 160);
        self.first_contradicted
            .get_or_insert_with(|| format!("first {label} contradicts its rack geometry: {why}"));
    }

    /// Classify one subject from its stock, its known reach (if any) and
    /// whether that reach is an exact span between two points.
    fn record(
        &mut self,
        subject: &Subject,
        stock: Option<Length>,
        reach: Option<(ExactCableReach, bool)>,
        missing_geometry: Option<String>,
    ) {
        let label = bounded_text(&subject.label, 160);
        match (stock, reach) {
            (Some(stock), Some((reach, exact))) if reach.minimum_reach() > stock => {
                self.assessed += 1;
                self.under_reach += 1;
                let kind = if exact {
                    self.exact_position_assessed += 1;
                    "exact connector span"
                } else {
                    self.rack_envelope_under_reach += 1;
                    "rack-envelope lower bound"
                };
                self.affected(subject);
                self.first_under_reach.get_or_insert_with(|| {
                    format!(
                        "first {label} needs at least {} but has {stock} ({kind})",
                        reach.minimum_reach()
                    )
                });
            }
            (Some(_), Some((_, true))) if missing_geometry.is_none() => {
                self.assessed += 1;
                self.exact_position_assessed += 1;
            }
            (Some(stock), Some((reach, false))) if missing_geometry.is_none() => {
                self.unassessed += 1;
                self.rack_envelope_bounded += 1;
                self.affected(subject);
                self.first_unassessed.get_or_insert_with(|| {
                    format!(
                        "first {label} has stock {stock} and meets its {} rack-envelope lower bound; exact reach is unknown",
                        reach.minimum_reach()
                    )
                });
            }
            (stock, reach) => {
                self.unassessed += 1;
                if stock.is_none() {
                    self.unknown_stock += 1;
                }
                if reach.is_none() || missing_geometry.is_some() {
                    self.unknown_geometry += 1;
                }
                self.affected(subject);
                self.first_unassessed.get_or_insert_with(|| {
                    let why = missing_geometry
                        .map(|why| format!(" ({why})"))
                        .unwrap_or_default();
                    // A partial bound from located ends is still a lower bound.
                    let minimum = reach.map_or_else(
                        || "unknown".to_owned(),
                        |(reach, _)| format!("at least {}", reach.minimum_reach()),
                    );
                    format!(
                        "first {label} has stock {} and minimum reach {minimum}{why}",
                        length_text(stock),
                    )
                });
            }
        }
    }
}

/// Why one connector end has no usable location.
enum Unlocated {
    /// The geometry is missing or unreadable: the cable is unassessed.
    Unknown(String),
    /// The authored position lies outside the placed envelope of the rack
    /// that holds its bound equipment: the geometry contradicts itself.
    Contradicted(String),
}

/// Locate one connector end. A connector whose own authored position cannot
/// be used is that cable's unknown geometry, with the reason; one outside
/// its rack's placed envelope is a contradiction.
fn locate_end<'f>(
    index: &CableReachIndex<'f>,
    connector: &'f ConnectorDef,
) -> Result<ReachEnd<'f>, Unlocated> {
    match index.connector_end(connector) {
        Ok(Some(end)) => Ok(end),
        Ok(None) => Err(Unlocated::Unknown(format!(
            "connector {} could not be located: no authored position or placed rack envelope",
            connector.id
        ))),
        Err(error @ CableReachError::OutsideRackEnvelope { .. }) => {
            Err(Unlocated::Contradicted(error.to_string()))
        }
        Err(error) => Err(Unlocated::Unknown(format!(
            "connector {} could not be located: {error}",
            connector.id
        ))),
    }
}

/// Assess every cable and keep the counts and the first example of each kind.
pub fn summarize_cable_length_feasibility(fabric: &FabricDef) -> CableReachSummary {
    let strand_assemblies = fabric
        .cable_assemblies
        .iter()
        .filter(|assembly| assembly.members.is_empty())
        .collect::<Vec<_>>();
    if let Some(summary) = over_budget(fabric.connectors.len(), strand_assemblies.len()) {
        return summary;
    }
    let estimated_cables = estimated_cable_count(fabric.connectors.len(), strand_assemblies.len());
    let could_not = |error: String| CableReachSummary::CouldNot {
        error,
        unassessed_cable_count: estimated_cables,
    };
    let index = match CableReachIndex::build(fabric) {
        Ok(index) => index,
        Err(error) => return could_not(error.to_string()),
    };
    let cables = match two_ended_cables(fabric) {
        Ok(cables) => cables,
        Err(error) => return could_not(error.to_string()),
    };
    let mut tally = Tally::default();
    let mut any_located = false;
    for cable in &cables {
        let subject = Subject {
            label: format!("cable '{}'", cable.id),
            mate_key: Some(cable.mate_key.to_owned()),
        };
        let stock = match exact_authored_pair_length(cable.a, cable.b) {
            Ok(stock) => stock,
            Err(error) => return could_not(error.to_string()),
        };
        let (a_end, b_end) = (locate_end(&index, cable.a), locate_end(&index, cable.b));
        any_located |= a_end.is_ok() || b_end.is_ok();
        let (reach, missing) = match (a_end, b_end) {
            (Ok(a), Ok(b)) => (
                Some((minimum_reach(&a, &b), !a.is_region() && !b.is_region())),
                None,
            ),
            (Err(Unlocated::Contradicted(why)), _) | (_, Err(Unlocated::Contradicted(why))) => {
                tally.contradicted(&subject, &why);
                continue;
            }
            (Err(Unlocated::Unknown(why)), _) | (_, Err(Unlocated::Unknown(why))) => {
                (None, Some(why))
            }
        };
        tally.record(&subject, stock, reach, missing);
    }
    for assembly in &strand_assemblies {
        let subject = Subject {
            label: format!("cable assembly '{}'", assembly.id),
            mate_key: None,
        };
        let AssemblyReach::Strands {
            reach,
            unknown_terminals,
            exact,
            ..
        } = index.assembly_reach(assembly)
        else {
            continue;
        };
        any_located |= reach.is_some();
        let missing = match (reach.is_some(), unknown_terminals.first()) {
            (_, Some(terminal)) => Some(format!("terminal {terminal} could not be located")),
            (false, None) => Some("no mated strand pair is located".to_owned()),
            (true, None) => None,
        };
        tally.record(
            &subject,
            assembly.length_nm,
            reach.map(|reach| (reach, exact)),
            missing,
        );
    }

    let total_cables = cables.len() + strand_assemblies.len();
    // A single affected two-ended cable has an exact native identity.
    // Aggregated warnings and assemblies keep no single location; a
    // display-truncated first example is not identity.
    let single_mate_key = (tally.under_reach + tally.unassessed + tally.contradicted_geometry == 1)
        .then_some(tally.affected_mate_key.flatten())
        .flatten();
    CableReachSummary::Assessed(CableReachFacts {
        physical_cable_count: total_cables,
        assembly_cable_count: strand_assemblies.len(),
        assessed: tally.assessed,
        under_reach: tally.under_reach,
        unassessed: tally.unassessed,
        exact_position_assessed: tally.exact_position_assessed,
        rack_envelope_under_reach: tally.rack_envelope_under_reach,
        rack_envelope_bounded: tally.rack_envelope_bounded,
        unknown_stock: tally.unknown_stock,
        unknown_geometry: tally.unknown_geometry,
        contradicted_geometry: tally.contradicted_geometry,
        first_contradicted: tally.first_contradicted,
        first_under_reach: tally.first_under_reach,
        first_unassessed: tally.first_unassessed,
        any_located,
        no_racks: fabric.racks.is_empty(),
        has_connections: !fabric.connections.is_empty(),
        single_mate_key,
    })
}

/// The cable-reach summary of a design that is not expanded and in which no end has a position
/// and no rack holds a cable's device: every cable is unassessed for want of a location, so the
/// counts follow from the number of cables and the tally of the first one. The sentence is the
/// one the flat code gives.
pub fn summarize_composed_cable_reach(reach: &ComposedCableReach) -> CableReachSummary {
    let (connector_ends, strands) = (
        usize::try_from(reach.connector_ends).unwrap_or(usize::MAX),
        usize::try_from(reach.strand_assemblies).unwrap_or(usize::MAX),
    );
    if let Some(summary) = over_budget(connector_ends, strands) {
        return summary;
    }
    if let Some(positioned) = &reach.positioned {
        return positioned.as_ref().clone();
    }
    if let Some(located) = &reach.located {
        return summarize_located_reach(reach, located, strands);
    }
    let mut tally = Tally::default();
    if let Some(first) = &reach.first {
        let (subject, why) = match &first.assembly_reason {
            Some(why) => (
                Subject {
                    label: format!("cable assembly '{}'", first.label),
                    mate_key: None,
                },
                why.clone(),
            ),
            None => (
                Subject {
                    label: format!("cable '{}'", first.label),
                    mate_key: Some(first.mate_key.clone()),
                },
                format!(
                    "connector {} could not be located: no authored position or placed rack envelope",
                    first.first_end_id
                ),
            ),
        };
        let stock = first
            .stock_nm
            .and_then(|nm| u64::try_from(nm).ok())
            .map(Length::from_nm);
        tally.record(&subject, stock, None, Some(why));
        // The first cable is one of `cables`; the others are counted, not recorded.
        let rest = reach.cables.saturating_sub(1);
        tally.unassessed += rest;
        tally.unknown_geometry += rest;
    }
    tally.unknown_stock = reach.unknown_stock;
    let single_mate_key = (tally.unassessed == 1)
        .then_some(tally.affected_mate_key.flatten())
        .flatten();
    CableReachSummary::Assessed(CableReachFacts {
        physical_cable_count: usize::try_from(reach.cables).unwrap_or(usize::MAX),
        assembly_cable_count: strands,
        assessed: tally.assessed,
        under_reach: tally.under_reach,
        unassessed: tally.unassessed,
        exact_position_assessed: tally.exact_position_assessed,
        rack_envelope_under_reach: tally.rack_envelope_under_reach,
        rack_envelope_bounded: tally.rack_envelope_bounded,
        unknown_stock: tally.unknown_stock,
        unknown_geometry: tally.unknown_geometry,
        contradicted_geometry: tally.contradicted_geometry,
        first_contradicted: tally.first_contradicted,
        first_under_reach: tally.first_under_reach,
        first_unassessed: tally.first_unassessed,
        any_located: false,
        no_racks: reach.racks == 0,
        has_connections: reach.has_connections,
        single_mate_key,
    })
}

/// The summary of a design with located racks (RT-ARCH-1021): no end is an exact point, so every
/// cable is unassessed, and the counts and the first cable are those the engine composed.
fn summarize_located_reach(
    reach: &ComposedCableReach,
    located: &LocatedReach,
    strands: usize,
) -> CableReachSummary {
    let mut tally = Tally::default();
    if let Some(first) = &located.first {
        let subject = Subject {
            label: format!("cable '{}'", first.label),
            mate_key: Some(first.label.clone()),
        };
        let stock = first
            .stock_nm
            .and_then(|nm| u64::try_from(nm).ok())
            .map(Length::from_nm);
        let known = first
            .minimum_reach_nm
            .map(|nm| (ExactCableReach::from_span_nm(nm), false));
        tally.record(&subject, stock, known, first.why.clone());
    }
    // The first cable is counted by `record`; the totals are the composed ones.
    tally.assessed = 0;
    tally.under_reach = located.under_reach;
    tally.unassessed = reach.cables.saturating_sub(located.under_reach);
    tally.rack_envelope_under_reach = located.under_reach;
    tally.rack_envelope_bounded = located.bounded;
    tally.unknown_stock = located.unknown_stock;
    tally.unknown_geometry = located.unknown_geometry;
    tally.exact_position_assessed = 0;
    let single_mate_key = (tally.under_reach + tally.unassessed == 1)
        .then_some(tally.affected_mate_key.flatten())
        .flatten();
    CableReachSummary::Assessed(CableReachFacts {
        physical_cable_count: usize::try_from(reach.cables).unwrap_or(usize::MAX),
        assembly_cable_count: strands,
        assessed: tally.assessed,
        under_reach: tally.under_reach,
        unassessed: tally.unassessed,
        exact_position_assessed: tally.exact_position_assessed,
        rack_envelope_under_reach: tally.rack_envelope_under_reach,
        rack_envelope_bounded: tally.rack_envelope_bounded,
        unknown_stock: tally.unknown_stock,
        unknown_geometry: tally.unknown_geometry,
        contradicted_geometry: 0,
        first_contradicted: None,
        first_under_reach: tally.first_under_reach,
        first_unassessed: tally.first_unassessed,
        any_located: located.any_located,
        no_racks: reach.racks == 0,
        has_connections: reach.has_connections,
        single_mate_key,
    })
}
