//! Track widths and clearances the routed copper actually uses, against the
//! board's own rules.
//!
//! The width and clearance that apply to a net come from its network
//! `(class ...)` rule, else the structure rule (see [`Dsn::rule_for`]). A
//! class width is the width the router is asked to use, not a fabrication
//! minimum, so a narrower track (a router neck-down) is reported, not
//! failed. Clearance is measured between routed copper (wires and vias) and
//! every other net's pads, wires and vias on the same layer, to the next
//! nanometer, against the larger of the two nets' clearances. Pad-to-pad
//! spacing is the footprint's, not the router's, and planes fill around
//! everything, so neither is measured. Hole clearance needs drill sizes,
//! which Specctra boards do not carry, so it is never assessed here.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::connectivity::board_items;
use crate::geometry::{overlaps, overlaps_strict, Bounds, Shape};
use crate::plane_fill::grown;
use crate::specctra::{Dsn, RoutedCopper};
use crate::units::{Nm, Point};
use crate::RouteError;

/// The narrowest routed track of a net, against the width its rule asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NarrowTrack {
    pub net: String,
    pub narrowest: Nm,
    pub rule: Nm,
    /// Wire segments of the net narrower than the rule.
    pub segments: usize,
}

/// Copper of two nets closer on one layer than the larger of their
/// clearances. `clearance` is the closest spacing, rounded up to the next
/// nanometer; zero means the copper touches (a short).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClearanceViolation {
    /// The two nets in name order; at least one has routed copper there.
    /// `(unconnected)` stands for a pad on no net.
    pub net: String,
    pub other: String,
    pub layer: String,
    pub clearance: Nm,
    pub rule: Nm,
    /// A point near the closest spacing.
    pub near: Point,
}

/// Where the closest spacing between routed copper and other nets is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClosestSpacing {
    pub net: String,
    pub other: String,
    pub layer: String,
    pub clearance: Nm,
    pub near: Point,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleReport {
    /// The narrowest routed track on the board, and its net.
    pub narrowest_track: Option<(String, Nm)>,
    /// Nets with tracks narrower than their rule width, by net.
    pub narrower_than_rule: Vec<NarrowTrack>,
    /// The closest spacing between routed copper and another net, measured
    /// out to twice the largest clearance rule; `None` when nothing is that
    /// close.
    pub closest_spacing: Option<ClosestSpacing>,
    /// Spacings below the rule, one per net pair and layer (the closest).
    pub clearance_violations: Vec<ClearanceViolation>,
    /// What could not be measured, and why.
    pub unassessed: Vec<String>,
}

impl RuleReport {
    /// Whether any measured spacing breaks the board's clearance rules.
    pub fn has_clearance_violations(&self) -> bool {
        !self.clearance_violations.is_empty()
    }
}

/// Measure `copper` on `dsn` against the board's rules.
pub fn measure_rules(dsn: &Dsn, copper: &RoutedCopper) -> Result<RuleReport, RouteError> {
    let mut report = RuleReport {
        unassessed: vec![
            "hole clearance: Specctra boards carry no drill sizes; check it in the EDA tool".into(),
        ],
        ..RuleReport::default()
    };

    // Widths.
    let mut narrow: BTreeMap<&str, NarrowTrack> = BTreeMap::new();
    let mut no_width_rule: Vec<&str> = Vec::new();
    for wire in &copper.wires {
        let width = Nm(wire.width);
        if report
            .narrowest_track
            .as_ref()
            .is_none_or(|(_, w)| width < *w)
        {
            report.narrowest_track = Some((wire.net.clone(), width));
        }
        let Some(rule) = dsn.rule_for(&wire.net).width.map(Nm) else {
            no_width_rule.push(&wire.net);
            continue;
        };
        if width < rule {
            let entry = narrow.entry(wire.net.as_str()).or_insert(NarrowTrack {
                net: wire.net.clone(),
                narrowest: width,
                rule,
                segments: 0,
            });
            entry.narrowest = entry.narrowest.min(width);
            entry.segments += wire.points.len().saturating_sub(1).max(1);
        }
    }
    report.narrower_than_rule = narrow.into_values().collect();
    no_width_rule.sort_unstable();
    no_width_rule.dedup();
    if !no_width_rule.is_empty() {
        report.unassessed.push(format!(
            "track width of {} nets: the board declares no width rule for them",
            no_width_rule.len()
        ));
    }

    // Clearances.
    let items = board_items(dsn, copper)?;
    let clearance_of = |net: &str| -> Option<u64> {
        if net.is_empty() {
            dsn.default_clearance
        } else {
            dsn.rule_for(net).clearance
        }
    };
    let Some(largest) = items.iter().filter_map(|b| clearance_of(&b.net)).max() else {
        report
            .unassessed
            .push("clearance: the board declares no clearance rule".into());
        return Ok(report);
    };
    // Spacings are measured out to twice the largest rule, so the closest
    // spacing is reported even when every spacing keeps its rule.
    let cap = largest.saturating_mul(2);
    // Shapes indexed on a grid by layer, each cell at least two windows.
    let cell = i64::try_from(cap.saturating_mul(4).max(500_000)).unwrap_or(i64::MAX / 4);
    let reach = i64::try_from(cap).unwrap_or(i64::MAX / 4);
    let cells = |b: &Bounds| {
        let (x0, x1) = (
            (b.min.x - reach).div_euclid(cell),
            (b.max.x + reach).div_euclid(cell),
        );
        let (y0, y1) = (
            (b.min.y - reach).div_euclid(cell),
            (b.max.y + reach).div_euclid(cell),
        );
        (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
    };
    let mut grid: HashMap<(usize, i64, i64), Vec<(usize, usize)>> = HashMap::new();
    for (i, board) in items.iter().enumerate() {
        for (k, (layer, shape)) in board.item.shapes.iter().enumerate() {
            let b = shape.bounds();
            let (x0, x1) = (b.min.x.div_euclid(cell), b.max.x.div_euclid(cell));
            let (y0, y1) = (b.min.y.div_euclid(cell), b.max.y.div_euclid(cell));
            for x in x0..=x1 {
                for y in y0..=y1 {
                    grid.entry((*layer, x, y)).or_default().push((i, k));
                }
            }
        }
    }

    let mut closest: BTreeMap<(String, String, usize), (u64, u64, Point, bool)> = BTreeMap::new();
    let mut no_rule: Vec<String> = Vec::new();
    let mut seen: Vec<(usize, usize)> = Vec::new();
    for (i, board) in items.iter().enumerate() {
        // Only routed copper is the router's doing.
        if board.item.pin.is_some() {
            continue;
        }
        for (layer, shape) in &board.item.shapes {
            seen.clear();
            for key in cells(&shape.bounds()) {
                let Some(entries) = grid.get(&(*layer, key.0, key.1)) else {
                    continue;
                };
                for &(j, k) in entries {
                    let other = &items[j];
                    if other.net == board.net || seen.contains(&(j, k)) {
                        continue;
                    }
                    // Each routed pair once.
                    if other.item.pin.is_none() && j < i {
                        continue;
                    }
                    seen.push((j, k));
                    let other_shape = &other.item.shapes[k].1;
                    let Some(spacing) = spacing_within(shape, other_shape, cap) else {
                        continue;
                    };
                    let rule = match (clearance_of(&board.net), clearance_of(&other.net)) {
                        (Some(a), Some(b)) => a.max(b),
                        (Some(a), None) | (None, Some(a)) => a,
                        (None, None) => {
                            no_rule.push(board.net.clone());
                            continue;
                        }
                    };
                    let near = midpoint(&shape.bounds(), &other_shape.bounds());
                    let other_name = if other.net.is_empty() {
                        "(unconnected)".to_string()
                    } else {
                        other.net.clone()
                    };
                    let (a, b) = if board.net <= other_name {
                        (board.net.clone(), other_name)
                    } else {
                        (other_name, board.net.clone())
                    };
                    let violates = overlaps_strict(&grown(shape, rule), other_shape);
                    let entry = closest
                        .entry((a, b, *layer))
                        .or_insert((spacing, rule, near, violates));
                    if spacing < entry.0 || (spacing == entry.0 && violates && !entry.3) {
                        *entry = (spacing, rule, near, violates);
                    }
                }
            }
        }
    }
    for ((net, other, layer), (spacing, rule, near, violates)) in &closest {
        let layer_name = dsn.layers[*layer].clone();
        if report
            .closest_spacing
            .as_ref()
            .is_none_or(|c| Nm(*spacing) < c.clearance)
        {
            report.closest_spacing = Some(ClosestSpacing {
                net: net.clone(),
                other: other.clone(),
                layer: layer_name.clone(),
                clearance: Nm(*spacing),
                near: *near,
            });
        }
        if *violates {
            report.clearance_violations.push(ClearanceViolation {
                net: net.clone(),
                other: other.clone(),
                layer: layer_name,
                clearance: Nm(*spacing),
                rule: Nm(*rule),
                near: *near,
            });
        }
    }
    report
        .clearance_violations
        .sort_by(|a, b| a.clearance.cmp(&b.clearance).then(a.net.cmp(&b.net)));
    no_rule.sort_unstable();
    no_rule.dedup();
    if !no_rule.is_empty() {
        report.unassessed.push(format!(
            "clearance of {} nets: the board declares no clearance rule for them",
            no_rule.len()
        ));
    }
    Ok(report)
}

/// The spacing between `a` and `b` rounded up to the next nanometer, when it
/// is at most `cap`.
fn spacing_within(a: &Shape, b: &Shape, cap: u64) -> Option<u64> {
    if !overlaps(&grown(a, cap), b) {
        return None;
    }
    // Smallest g with overlap: the spacing d satisfies g - 1 < d <= g.
    let (mut lo, mut hi) = (0u64, cap);
    if overlaps(a, b) {
        return Some(0);
    }
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if overlaps(&grown(a, mid), b) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Some(hi)
}

fn midpoint(a: &Bounds, b: &Bounds) -> Point {
    // Centre of the gap (or overlap) between two boxes.
    let x0 = a.min.x.max(b.min.x);
    let x1 = a.max.x.min(b.max.x);
    let y0 = a.min.y.max(b.min.y);
    let y1 = a.max.y.min(b.max.y);
    Point::new((x0 + x1) / 2, (y0 + y1) / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capsule(x0: i64, x1: i64, y: i64, width: u64) -> Shape {
        Shape::Capsule {
            a: Point::new(x0, y),
            b: Point::new(x1, y),
            width,
        }
    }

    #[test]
    fn class_rules_set_width_and_clearance() {
        use crate::specctra::{parse_dsn, tests::SMALL_DSN};
        // SIG is in a class asking for 0.3 mm track and 0.4 mm clearance; the
        // structure asks 0.2 mm for both. SIG is routed 0.2 mm wide and a GND
        // wire runs 0.3 mm from it.
        let text = SMALL_DSN
            .replace(
                "    (layer F.Cu (type signal))",
                "    (rule (width 200) (clearance 200))\n    (layer F.Cu (type signal))",
            )
            .replace(
                "    (net \"N C\" (pins R2-2))",
                "    (net \"N C\" (pins R2-2))\n    (class fat SIG (rule (width 300) (clearance 400)))",
            )
            .replace(
                "(net SIG)(type normal))",
                "(net SIG)(type normal))\n    (wire (path F.Cu 200  2500 -1500  3500 -1500)(net GND))",
            );
        let dsn = parse_dsn(&text).unwrap();
        assert_eq!(dsn.rule_for("SIG").width, Some(300_000));
        assert_eq!(dsn.rule_for("GND").clearance, Some(200_000));
        let report = measure_rules(&dsn, &dsn.wiring).unwrap();
        assert_eq!(
            report.narrower_than_rule,
            [NarrowTrack {
                net: "SIG".into(),
                narrowest: Nm(200_000),
                rule: Nm(300_000),
                segments: 2,
            }]
        );
        // SIG's own wire also ends 0.15 mm from R2's other pad.
        let found: Vec<(&str, &str, Nm, Nm)> = report
            .clearance_violations
            .iter()
            .map(|v| (v.net.as_str(), v.other.as_str(), v.clearance, v.rule))
            .collect();
        assert_eq!(
            found,
            [
                ("N C", "SIG", Nm(150_000), Nm(400_000)),
                ("GND", "SIG", Nm(300_000), Nm(400_000)),
            ]
        );
        assert_eq!(report.closest_spacing.unwrap().clearance, Nm(150_000));
        assert!(report.unassessed[0].starts_with("hole clearance"));

        // Moved 0.45 mm away, GND keeps the rule.
        let far = text.replace("2500 -1500  3500 -1500", "2500 -1650  3500 -1650");
        let dsn = parse_dsn(&far).unwrap();
        let report = measure_rules(&dsn, &dsn.wiring).unwrap();
        assert!(report.clearance_violations.iter().all(|v| v.net != "GND"));
    }

    #[test]
    fn spacing_is_exact_to_the_next_nanometer() {
        // Edges at y = 50 and y = 140: 90 nm apart.
        let a = capsule(0, 1000, 0, 100);
        let b = capsule(0, 1000, 190, 100);
        assert_eq!(spacing_within(&a, &b, 200), Some(90));
        assert_eq!(spacing_within(&a, &b, 89), None);
        assert_eq!(spacing_within(&a, &b, 90), Some(90));
        // Touching copper is a short.
        let c = capsule(0, 1000, 100, 100);
        assert_eq!(spacing_within(&a, &c, 90), Some(0));
    }

    #[test]
    fn strict_clearance_compares_before_rounding_and_keeps_offending_pair() {
        use crate::specctra::{parse_dsn, tests::SMALL_DSN, Wire};

        let make_dsn = || {
            let text = SMALL_DSN.replace(
                "    (layer F.Cu (type signal))",
                "    (rule (width 100) (clearance 100))\n    (layer F.Cu (type signal))",
            );
            parse_dsn(&text).unwrap()
        };
        let dsn = make_dsn();
        let make_copper = |w2: u64| RoutedCopper {
            wires: vec![
                Wire {
                    net: "SIG".into(),
                    layer: "F.Cu".into(),
                    width: 100_000,
                    route_type: Some("normal".into()),
                    points: vec![Point::new(0, 0), Point::new(1_000_000, 0)],
                },
                Wire {
                    net: "GND".into(),
                    layer: "F.Cu".into(),
                    width: w2,
                    route_type: Some("normal".into()),
                    points: vec![Point::new(0, 200_000), Point::new(1_000_000, 200_000)],
                },
            ],
            vias: Vec::new(),
            padstacks: Default::default(),
            unsupported: Vec::new(),
        };

        // Width 100,001 nm => exact gap 99,999.5 nm (< 100,000 nm rule):
        // rounds to 100,000 nm for display, yet must report 1 violation.
        let half_nm_short = measure_rules(&dsn, &make_copper(100_001)).unwrap();
        assert_eq!(
            half_nm_short.closest_spacing.as_ref().unwrap().clearance,
            Nm(100_000)
        );
        assert_eq!(half_nm_short.clearance_violations.len(), 1);
        assert_eq!(half_nm_short.clearance_violations[0].clearance, Nm(100_000));
        assert_eq!(half_nm_short.clearance_violations[0].rule, Nm(100_000));

        // Width 100,002 nm => exact gap 99,999.0 nm: 1 violation at 99,999 nm.
        let one_nm_short = measure_rules(&dsn, &make_copper(100_002)).unwrap();
        assert_eq!(one_nm_short.clearance_violations.len(), 1);
        assert_eq!(one_nm_short.clearance_violations[0].clearance, Nm(99_999));

        // Width 100,000 nm => exact gap 100,000.0 nm: exact equality is allowed.
        let exact_ok = measure_rules(&dsn, &make_copper(100_000)).unwrap();
        assert_eq!(
            exact_ok.closest_spacing.as_ref().unwrap().clearance,
            Nm(100_000)
        );
        assert!(exact_ok.clearance_violations.is_empty());

        // Diagonal gap just below 100,000 nm:
        // Two dots at (0, 0) and (141_421, 141_421), width 100,000 =>
        // center distance sqrt(2 * 141_421^2) = 199_999.496... nm,
        // edge gap = 99_999.496... nm (< 100,000 nm), rounded display = 100,000 nm.
        let diag_copper = RoutedCopper {
            wires: vec![
                Wire {
                    net: "SIG".into(),
                    layer: "F.Cu".into(),
                    width: 100_000,
                    route_type: Some("normal".into()),
                    points: vec![Point::new(0, 0)],
                },
                Wire {
                    net: "GND".into(),
                    layer: "F.Cu".into(),
                    width: 100_000,
                    route_type: Some("normal".into()),
                    points: vec![Point::new(141_421, 141_421)],
                },
            ],
            vias: Vec::new(),
            padstacks: Default::default(),
            unsupported: Vec::new(),
        };
        let diag_report = measure_rules(&dsn, &diag_copper).unwrap();
        assert_eq!(diag_report.clearance_violations.len(), 1);
        assert_eq!(diag_report.clearance_violations[0].clearance, Nm(100_000));

        // Two pairs on the same nets & layer both rounding to 100,000 nm:
        // one exact at 100,000.0 nm near y=100,000 and one violating at 99,999.5 nm near y=1,100,000.
        // Both input orders must retain the violation and report the offending location.
        let ok_pair = [
            Wire {
                net: "SIG".into(),
                layer: "F.Cu".into(),
                width: 100_000,
                route_type: Some("normal".into()),
                points: vec![Point::new(0, 0), Point::new(500_000, 0)],
            },
            Wire {
                net: "GND".into(),
                layer: "F.Cu".into(),
                width: 100_000,
                route_type: Some("normal".into()),
                points: vec![Point::new(0, 200_000), Point::new(500_000, 200_000)],
            },
        ];
        let bad_pair = [
            Wire {
                net: "SIG".into(),
                layer: "F.Cu".into(),
                width: 100_000,
                route_type: Some("normal".into()),
                points: vec![Point::new(0, 1_000_000), Point::new(500_000, 1_000_000)],
            },
            Wire {
                net: "GND".into(),
                layer: "F.Cu".into(),
                width: 100_001,
                route_type: Some("normal".into()),
                points: vec![Point::new(0, 1_200_000), Point::new(500_000, 1_200_000)],
            },
        ];
        for wires in [
            vec![
                ok_pair[0].clone(),
                ok_pair[1].clone(),
                bad_pair[0].clone(),
                bad_pair[1].clone(),
            ],
            vec![
                bad_pair[0].clone(),
                bad_pair[1].clone(),
                ok_pair[0].clone(),
                ok_pair[1].clone(),
            ],
        ] {
            let report = measure_rules(
                &dsn,
                &RoutedCopper {
                    wires,
                    vias: Vec::new(),
                    padstacks: Default::default(),
                    unsupported: Vec::new(),
                },
            )
            .unwrap();
            assert_eq!(report.clearance_violations.len(), 1);
            assert_eq!(
                report.clearance_violations[0].near,
                Point::new(250_000, 1_099_999)
            );
        }
    }
}
