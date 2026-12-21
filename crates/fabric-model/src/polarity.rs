//! Position maps of a fiber link (RT-ARCH-817, "Fiber type, grade and polarity").
//!
//! A *position* is a zero-based fiber position of a connector face. A connector profile
//! ([`ConnectorSpec`]) states, per lane, the position its optic transmits on and the position it
//! receives on (`ActiveTxRxPair`); the rest of the shell is unused. A link works when, end to end,
//! the position the near optic transmits on arrives on the position the far optic receives on,
//! lane for lane, and the far optic's transmit position arrives on the near optic's receive
//! position.
//!
//! Every component of the path is a map of positions:
//!
//! - a cable states the manufactured type a designer orders ([`PolarityType`]): type A keeps
//!   `p`, type B reverses it to `N-1-p`, type C flips each pair `p <-> p^1` (`N` is the cable's
//!   connector's position count; a duplex cord is the `N = 2` case, where type C is refused);
//! - a passive part states, per face, its adapter ([`FaceAdapter`]: key-up to key-down keeps `p`,
//!   key-up to key-up reverses it) and, inside the part along the lane map the model already has,
//!   whether a lane's transmit position goes to the mapped lane's transmit position
//!   ([`FiberMap::Straight`]) or to its receive position ([`FiberMap::Crossed`]).
//!
//! The maps are composed as positions along the route walk, never as a parity shortcut, so a path
//! that mixes types is right by construction. [`trace`] is that composition.
use crate::{
    connector_geometry::ConnectorSpec,
    optical::{PolarityDirection, PolarityFault, PolarityFaultKind, PolarityWalk},
    types::PolarityType,
};
use serde::{Deserialize, Serialize};

/// RT-ARCH-817: the manufactured polarity type of a cable, by the cable's mate key. It is stated on
/// a connection that is exactly one cable with a stated type; a cable inside a passive path of
/// several cables has no connection of its own and its type is not recorded, never guessed. The
/// materialization and its validation both read it here, so they agree on what a cable states.
pub fn cable_polarities(
    fabric: &crate::types::FabricDef,
) -> std::collections::HashMap<&str, PolarityType> {
    cable_polarities_from(&fabric.connections)
}

/// The same polarity inference for a scoped set of complete connections.
pub fn cable_polarities_from(
    connections: &[crate::types::ConnectionDef],
) -> std::collections::HashMap<&str, PolarityType> {
    connections
        .iter()
        .filter_map(
            |connection| match (connection.polarity, &connection.segment_cable_ids[..]) {
                (Some(polarity), [cable]) => Some((cable.as_str(), polarity)),
                _ => None,
            },
        )
        .collect()
}

/// How the adapter at one face of a passive part mates a cable to it (RT-ARCH-817).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaceAdapter {
    /// Key-up to key-down: a cable's position `p` meets the part's position `p`.
    KeyUpKeyDown,
    /// Key-up to key-up: a cable's position `p` meets the part's position `N-1-p`.
    KeyUpKeyUp,
}

impl FaceAdapter {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::KeyUpKeyDown => "key_up_key_down",
            Self::KeyUpKeyUp => "key_up_key_up",
        }
    }

    /// The position a fiber at `position` of a face of `positions` positions meets across the
    /// adapter. An involution: the same position maps back.
    pub const fn map(self, positions: u16, position: u16) -> u16 {
        match self {
            Self::KeyUpKeyDown => position,
            Self::KeyUpKeyUp => positions - 1 - position,
        }
    }
}

/// What a passive part does to a lane's two positions between its faces (RT-ARCH-817).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FiberMap {
    /// A lane's transmit position goes to the mapped lane's transmit position.
    Straight,
    /// A lane's transmit position goes to the mapped lane's receive position (and its receive to
    /// the transmit).
    Crossed,
}

impl FiberMap {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Straight => "straight",
            Self::Crossed => "crossed",
        }
    }
}

/// The name a cable's manufactured type has in a specification.
pub const fn polarity_name(polarity: PolarityType) -> &'static str {
    match polarity {
        PolarityType::TypeA => "type_a",
        PolarityType::TypeB => "type_b",
        PolarityType::TypeC => "type_c",
    }
}

/// The manufactured type a specification names.
pub fn parse_polarity(name: &str) -> Option<PolarityType> {
    match name {
        "type_a" => Some(PolarityType::TypeA),
        "type_b" => Some(PolarityType::TypeB),
        "type_c" => Some(PolarityType::TypeC),
        _ => None,
    }
}

/// Whether a named type is defined on a connector of `positions` positions. Type C flips pairs
/// of positions, so it needs an even count, and it is refused on a 2-position connector (where it
/// would be type B under another name).
pub fn check_named_type(polarity: PolarityType, positions: u16) -> Result<(), String> {
    let name = polarity_name(polarity);
    match polarity {
        PolarityType::TypeA | PolarityType::TypeB if positions >= 2 => Ok(()),
        PolarityType::TypeC if positions >= 4 && positions % 2 == 0 => Ok(()),
        PolarityType::TypeC if positions == 2 => Err(format!(
            "polarity {name} is refused on a 2-position connector; a duplex cord is straight \
             (type_a) or crossed (type_b)"
        )),
        _ => Err(format!(
            "polarity {name} is not defined on a connector of {positions} position(s)"
        )),
    }
}

/// The position a cable of manufactured type `polarity` carries `position` of one end to on the
/// other end. `None` when the type is not defined on the connector or the position is outside it.
pub fn named_map(polarity: PolarityType, positions: u16, position: u16) -> Option<u16> {
    if position >= positions || check_named_type(polarity, positions).is_err() {
        return None;
    }
    Some(match polarity {
        PolarityType::TypeA => position,
        PolarityType::TypeB => positions - 1 - position,
        PolarityType::TypeC => position ^ 1,
    })
}

/// Where the two positions of one lane of a profile go under a map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneImage {
    /// The lane the pair lands on.
    pub to_lane: usize,
    /// The transmit position lands on that lane's receive position (and the receive on its
    /// transmit); otherwise transmit lands on transmit.
    pub swapped: bool,
}

/// Which lane of `profile`, and which role of it, `position` is.
fn role_of(profile: &ConnectorSpec, position: u16) -> Option<(usize, bool)> {
    profile
        .active_pairs
        .iter()
        .enumerate()
        .find_map(|(lane, pair)| {
            if u16::from(pair.tx_position) == position {
                Some((lane, true))
            } else if u16::from(pair.rx_position) == position {
                Some((lane, false))
            } else {
                None
            }
        })
}

/// The lane permutation and the per-lane swap a manufactured type induces under a connector
/// profile. A lane whose two positions do not land on the two positions of one lane (an unused
/// position, or two lanes) is an error that names it: such a cable splits an active pair.
pub fn induced_lanes(
    polarity: PolarityType,
    profile: &ConnectorSpec,
) -> Result<Vec<LaneImage>, String> {
    let n = u16::from(profile.position_count);
    check_named_type(polarity, n)?;
    let name = polarity_name(polarity);
    let mut lanes = Vec::with_capacity(profile.active_pairs.len());
    for (lane, pair) in profile.active_pairs.iter().enumerate() {
        let image = |position: u8| {
            named_map(polarity, n, u16::from(position)).and_then(|to| role_of(profile, to))
        };
        match (image(pair.tx_position), image(pair.rx_position)) {
            (Some((a, a_tx)), Some((b, b_tx))) if a == b && a_tx != b_tx => {
                lanes.push(LaneImage {
                    to_lane: a,
                    swapped: !a_tx,
                });
            }
            _ => {
                return Err(format!(
                    "polarity {name} sends the two positions of lane {lane} ({} and {}) to \
                     positions that are not the two positions of one lane",
                    pair.tx_position, pair.rx_position
                ));
            }
        }
    }
    Ok(lanes)
}

/// Check that a named type respects the lane structure the cable already has: every lane lands
/// on the lane the model's own lane map sends it to (`destinations[lane]`). The error names the
/// type and the lanes.
pub fn check_lane_map(
    polarity: PolarityType,
    profile: &ConnectorSpec,
    destinations: &[usize],
) -> Result<(), String> {
    let induced = induced_lanes(polarity, profile)?;
    let name = polarity_name(polarity);
    let moved: Vec<String> = induced
        .iter()
        .enumerate()
        .filter(|(lane, image)| destinations.get(*lane) != Some(&image.to_lane))
        .map(|(lane, image)| {
            format!(
                "lane {lane} to lane {} (the cable's lane map sends it to lane {})",
                image.to_lane,
                destinations
                    .get(lane)
                    .map_or("?".to_owned(), ToString::to_string)
            )
        })
        .collect();
    if moved.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "polarity {name} permutes lanes differently from the cable's lane map: {}",
            moved.join(", ")
        ))
    }
}

/// One step of a link in the direction of the walk, with the facts a position map needs.
#[derive(Debug, Clone, Copy)]
pub enum Hop<'a> {
    /// A cable: the manufactured type (absent when unstated), the connector profile at each end
    /// and the lane the link occupies at each end.
    Cable {
        polarity: Option<PolarityType>,
        entry: &'a ConnectorSpec,
        exit: &'a ConnectorSpec,
        lane_in: usize,
        lane_out: usize,
    },
    /// A passive part: the adapter at the face the link enters and at the face it leaves (absent
    /// when unstated) and the fiber map inside (absent when unstated). An adapter of one mated
    /// pair states its one adapter at the entry, a keeping adapter at the exit and a straight map.
    Panel {
        entry: &'a ConnectorSpec,
        exit: &'a ConnectorSpec,
        lane_in: usize,
        lane_out: usize,
        adapter_in: Option<FaceAdapter>,
        adapter_out: Option<FaceAdapter>,
        map: Option<FiberMap>,
    },
}

/// What a step of the link has not stated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Gap {
    /// A cable's manufactured type, or a type the connector does not define.
    Polarity,
    FaceAdapter,
    FiberMap,
    /// The lane of the link on a face is not one the profile has (or the face is not lane
    /// granular), so its positions cannot be named.
    Lane,
}

impl Gap {
    pub const fn term(self) -> &'static str {
        match self {
            Self::Polarity => "polarity",
            Self::FaceAdapter => "face_adapter",
            Self::FiberMap => "fiber_map",
            Self::Lane => "lane",
        }
    }
}

/// The unstated terms of the steps of a link: `(step, gap)`.
pub fn gaps(start: &ConnectorSpec, lane: usize, hops: &[Hop<'_>]) -> Vec<(usize, Gap)> {
    let mut out = Vec::new();
    if start.active_pairs.get(lane).is_none() {
        out.push((0, Gap::Lane));
    }
    for (index, hop) in hops.iter().enumerate() {
        match *hop {
            Hop::Cable {
                polarity,
                entry,
                exit,
                lane_in,
                lane_out,
            } => {
                let n = u16::from(entry.position_count);
                if polarity.is_none_or(|p| {
                    entry.position_count != exit.position_count || check_named_type(p, n).is_err()
                }) {
                    out.push((index, Gap::Polarity));
                }
                if entry.active_pairs.get(lane_in).is_none()
                    || exit.active_pairs.get(lane_out).is_none()
                {
                    out.push((index, Gap::Lane));
                }
            }
            Hop::Panel {
                entry,
                exit,
                lane_in,
                lane_out,
                adapter_in,
                adapter_out,
                map,
            } => {
                if adapter_in.is_none() || adapter_out.is_none() {
                    out.push((index, Gap::FaceAdapter));
                }
                if map.is_none() {
                    out.push((index, Gap::FiberMap));
                }
                if entry.active_pairs.get(lane_in).is_none()
                    || exit.active_pairs.get(lane_out).is_none()
                {
                    out.push((index, Gap::Lane));
                }
            }
        }
    }
    out
}

/// The place a position on a lane stands: is `position` the transmit or the receive position of
/// the lane `lane` of `profile`?
fn on_lane(profile: &ConnectorSpec, lane: usize, position: u16) -> Option<bool> {
    let pair = profile.active_pairs.get(lane)?;
    if u16::from(pair.tx_position) == position {
        Some(true)
    } else if u16::from(pair.rx_position) == position {
        Some(false)
    } else {
        None
    }
}

/// Follow one position along the hops. Every step maps the position it receives; the position
/// must stay on the lane the link follows after each step. Returns the position at the start and
/// after each step, and the first step where it left its lane.
fn follow(start_position: u16, hops: &[Hop<'_>]) -> (Vec<u16>, Option<usize>) {
    let mut position = start_position;
    let mut trail = vec![position];
    for (index, hop) in hops.iter().enumerate() {
        let next = match *hop {
            Hop::Cable {
                polarity,
                entry,
                exit,
                lane_out,
                ..
            } => polarity
                .and_then(|p| named_map(p, u16::from(entry.position_count), position))
                .filter(|mapped| on_lane(exit, lane_out, *mapped).is_some()),
            Hop::Panel {
                entry,
                exit,
                lane_in,
                lane_out,
                adapter_in,
                adapter_out,
                map,
            } => (|| {
                let met = adapter_in?.map(u16::from(entry.position_count), position);
                let is_tx = on_lane(entry, lane_in, met)?;
                let out_tx = match map? {
                    FiberMap::Straight => is_tx,
                    FiberMap::Crossed => !is_tx,
                };
                let pair = exit.active_pairs.get(lane_out)?;
                let inside = u16::from(if out_tx {
                    pair.tx_position
                } else {
                    pair.rx_position
                });
                let leaving = adapter_out?.map(u16::from(exit.position_count), inside);
                on_lane(exit, lane_out, leaving).map(|_| leaving)
            })(),
        };
        match next {
            Some(next) => {
                position = next;
                trail.push(position);
            }
            None => return (trail, Some(index)),
        }
    }
    (trail, None)
}

/// Compose the position maps along `hops` from the lane `lane` of the face `start`, and decide
/// whether the link works: the near transmit position must arrive on the far lane's receive
/// position and the near receive position on its transmit position. `Err` lists the steps that
/// state nothing to compose (never a pass). `Ok` holds the trails of both positions and, when the
/// link does not work, the first place it goes wrong (the transmit direction first).
pub fn trace(
    start: &ConnectorSpec,
    lane: usize,
    hops: &[Hop<'_>],
) -> Result<PolarityWalk, Vec<(usize, Gap)>> {
    let missing = gaps(start, lane, hops);
    if !missing.is_empty() || hops.is_empty() {
        return Err(missing);
    }
    let pair = start.active_pairs[lane];
    let last = hops.len() - 1;
    let (far, far_lane) = match hops[last] {
        Hop::Cable { exit, lane_out, .. } | Hop::Panel { exit, lane_out, .. } => (exit, lane_out),
    };
    let far_pair = far.active_pairs[far_lane];
    let mut fault = None;
    let mut run = |from: u8, want: u8, direction: PolarityDirection| {
        let (trail, left) = follow(u16::from(from), hops);
        if fault.is_none() {
            if let Some(step) = left {
                fault = Some(PolarityFault {
                    direction,
                    kind: PolarityFaultKind::WrongLane,
                    step,
                });
            } else if trail.last() != Some(&u16::from(want)) {
                // On the far lane, on the position that is not the wanted one: the same role as
                // the position that set out.
                fault = Some(PolarityFault {
                    direction,
                    kind: match direction {
                        PolarityDirection::Transmit => {
                            PolarityFaultKind::TransmitterMeetsTransmitter
                        }
                        PolarityDirection::Receive => PolarityFaultKind::ReceiverMeetsReceiver,
                    },
                    step: last,
                });
            }
        }
        trail
    };
    let transmit = run(
        pair.tx_position,
        far_pair.rx_position,
        PolarityDirection::Transmit,
    );
    let receive = run(
        pair.rx_position,
        far_pair.tx_position,
        PolarityDirection::Receive,
    );
    Ok(PolarityWalk {
        lane: u32::try_from(lane).unwrap_or(u32::MAX),
        transmit,
        receive,
        maps: Vec::new(),
        fault,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connector_geometry::{standard_connector_profile, ConnectorType};
    use proptest::prelude::*;

    fn profile(connector: ConnectorType) -> ConnectorSpec {
        standard_connector_profile(connector).unwrap()
    }

    #[test]
    fn the_three_named_types_are_position_maps() {
        // Straight, reversed and pair-flipped, on a 12-position connector.
        for p in 0..12 {
            assert_eq!(named_map(PolarityType::TypeA, 12, p), Some(p));
            assert_eq!(named_map(PolarityType::TypeB, 12, p), Some(11 - p));
            assert_eq!(named_map(PolarityType::TypeC, 12, p), Some(p ^ 1));
        }
        // A duplex cord is the two-position case: straight or crossed; type C is refused.
        assert_eq!(named_map(PolarityType::TypeA, 2, 0), Some(0));
        assert_eq!(named_map(PolarityType::TypeB, 2, 0), Some(1));
        assert_eq!(named_map(PolarityType::TypeB, 2, 1), Some(0));
        assert!(check_named_type(PolarityType::TypeC, 2)
            .unwrap_err()
            .contains("2-position"));
        assert_eq!(named_map(PolarityType::TypeC, 2, 0), None);
        // A position outside the connector is no position.
        assert_eq!(named_map(PolarityType::TypeA, 12, 12), None);
        // The adapters.
        assert_eq!(FaceAdapter::KeyUpKeyDown.map(12, 3), 3);
        assert_eq!(FaceAdapter::KeyUpKeyUp.map(12, 3), 8);
        assert_eq!(FaceAdapter::KeyUpKeyUp.map(2, 0), 1);
    }

    #[test]
    fn each_type_induces_a_lane_permutation_and_swap_under_the_builtin_profiles() {
        // Mpo12: four lanes, transmit on 0..3, receive on 8..11.
        let mpo12 = profile(ConnectorType::Mpo12);
        let a = induced_lanes(PolarityType::TypeA, &mpo12).unwrap();
        assert_eq!(
            a.iter().map(|i| (i.to_lane, i.swapped)).collect::<Vec<_>>(),
            [(0, false), (1, false), (2, false), (3, false)]
        );
        // Type B: tx k goes to 11-k, which is the receive position of lane 3-k.
        let b = induced_lanes(PolarityType::TypeB, &mpo12).unwrap();
        assert_eq!(
            b.iter().map(|i| (i.to_lane, i.swapped)).collect::<Vec<_>>(),
            [(3, true), (2, true), (1, true), (0, true)]
        );
        // Type C: tx 0 goes to 1 (tx of lane 1), rx 8 to 9: lanes swap in twos, no tx/rx swap.
        let c = induced_lanes(PolarityType::TypeC, &mpo12).unwrap();
        assert_eq!(
            c.iter().map(|i| (i.to_lane, i.swapped)).collect::<Vec<_>>(),
            [(1, false), (0, false), (3, false), (2, false)]
        );
        // Mpo8: transmit on 0..3, receive on 4..7.
        let mpo8 = profile(ConnectorType::Mpo8);
        let b = induced_lanes(PolarityType::TypeB, &mpo8).unwrap();
        assert_eq!(
            b.iter().map(|i| (i.to_lane, i.swapped)).collect::<Vec<_>>(),
            [(3, true), (2, true), (1, true), (0, true)]
        );
        let c = induced_lanes(PolarityType::TypeC, &mpo8).unwrap();
        assert_eq!(
            c.iter().map(|i| (i.to_lane, i.swapped)).collect::<Vec<_>>(),
            [(1, false), (0, false), (3, false), (2, false)]
        );
        // LcDuplex: one lane; straight keeps, crossed swaps; type C is refused.
        let lc = profile(ConnectorType::LcDuplex);
        let a = induced_lanes(PolarityType::TypeA, &lc).unwrap();
        assert_eq!((a[0].to_lane, a[0].swapped), (0, false));
        let b = induced_lanes(PolarityType::TypeB, &lc).unwrap();
        assert_eq!((b[0].to_lane, b[0].swapped), (0, true));
        assert!(induced_lanes(PolarityType::TypeC, &lc).is_err());
    }

    #[test]
    fn a_type_that_moves_lanes_is_refused_naming_the_type_and_the_lanes() {
        let mpo12 = profile(ConnectorType::Mpo12);
        let identity = [0, 1, 2, 3];
        check_lane_map(PolarityType::TypeA, &mpo12, &identity).unwrap();
        let error = check_lane_map(PolarityType::TypeC, &mpo12, &identity).unwrap_err();
        assert!(
            error.contains("type_c") && error.contains("lane 0 to lane 1"),
            "{error}"
        );
        let error = check_lane_map(PolarityType::TypeB, &mpo12, &identity).unwrap_err();
        assert!(
            error.contains("type_b") && error.contains("lane 0 to lane 3"),
            "{error}"
        );
        // A cable whose own lane map reverses its lanes is the one type B respects.
        check_lane_map(PolarityType::TypeB, &mpo12, &[3, 2, 1, 0]).unwrap();
        // A pair split across lanes is refused: an Mpo12 profile whose positions 4..7 are unused
        // under type B lands lane positions on unused positions.
        let split = ConnectorSpec {
            position_count: 12,
            active_pairs: vec![
                crate::connector_geometry::ActiveTxRxPair {
                    tx_position: 0,
                    rx_position: 1,
                },
                crate::connector_geometry::ActiveTxRxPair {
                    tx_position: 2,
                    rx_position: 3,
                },
            ],
            unused_positions: vec![4, 5, 6, 7, 8, 9, 10, 11],
        };
        let error = induced_lanes(PolarityType::TypeB, &split).unwrap_err();
        assert!(
            error.contains("not the two positions of one lane"),
            "{error}"
        );
        // Type A on the same profile keeps each lane whole.
        induced_lanes(PolarityType::TypeA, &split).unwrap();
    }

    fn cable<'a>(polarity: PolarityType, profile: &'a ConnectorSpec, lane: usize) -> Hop<'a> {
        Hop::Cable {
            polarity: Some(polarity),
            entry: profile,
            exit: profile,
            lane_in: lane,
            lane_out: lane,
        }
    }

    #[test]
    fn a_straight_cord_between_two_duplex_optics_meets_transmitter_to_transmitter() {
        let lc = profile(ConnectorType::LcDuplex);
        let straight = trace(&lc, 0, &[cable(PolarityType::TypeA, &lc, 0)]).unwrap();
        assert_eq!(straight.transmit, [0, 0]);
        let fault = straight.fault.unwrap();
        assert_eq!(fault.kind, PolarityFaultKind::TransmitterMeetsTransmitter);
        assert_eq!(fault.step, 0);
        // A crossed cord lands the transmitter on the receiver, both ways.
        let crossed = trace(&lc, 0, &[cable(PolarityType::TypeB, &lc, 0)]).unwrap();
        assert_eq!(crossed.transmit, [0, 1]);
        assert_eq!(crossed.receive, [1, 0]);
        assert!(crossed.fault.is_none());
        // Two crossed cords cancel.
        let two = trace(
            &lc,
            0,
            &[
                cable(PolarityType::TypeB, &lc, 0),
                cable(PolarityType::TypeB, &lc, 0),
            ],
        )
        .unwrap();
        assert!(two.fault.is_some());
    }

    #[test]
    fn an_unstated_map_is_never_composed() {
        let lc = profile(ConnectorType::LcDuplex);
        let unstated = Hop::Cable {
            polarity: None,
            entry: &lc,
            exit: &lc,
            lane_in: 0,
            lane_out: 0,
        };
        assert_eq!(
            trace(&lc, 0, &[unstated]).unwrap_err(),
            [(0, Gap::Polarity)]
        );
        let panel = Hop::Panel {
            entry: &lc,
            exit: &lc,
            lane_in: 0,
            lane_out: 0,
            adapter_in: None,
            adapter_out: Some(FaceAdapter::KeyUpKeyDown),
            map: None,
        };
        assert_eq!(
            trace(&lc, 0, &[panel]).unwrap_err(),
            [(0, Gap::FaceAdapter), (0, Gap::FiberMap)]
        );
        assert_eq!(trace(&lc, 3, &[]).unwrap_err(), [(0, Gap::Lane)]);
    }

    #[test]
    fn a_reversing_adapter_on_a_four_lane_face_leaves_the_lane() {
        let mpo12 = profile(ConnectorType::Mpo12);
        let hops = [
            cable(PolarityType::TypeA, &mpo12, 1),
            Hop::Panel {
                entry: &mpo12,
                exit: &mpo12,
                lane_in: 1,
                lane_out: 1,
                adapter_in: Some(FaceAdapter::KeyUpKeyUp),
                adapter_out: Some(FaceAdapter::KeyUpKeyDown),
                map: Some(FiberMap::Crossed),
            },
            cable(PolarityType::TypeA, &mpo12, 1),
        ];
        // Lane 1 transmits on 1; the reversing adapter meets it at 10, the receive position of
        // lane 2: the position left the lane at the panel (step 1).
        let walk = trace(&mpo12, 1, &hops).unwrap();
        let fault = walk.fault.unwrap();
        assert_eq!(fault.kind, PolarityFaultKind::WrongLane);
        assert_eq!(fault.step, 1);
    }

    /// A random type, adapter or map on a face of a connector with `lanes` lanes.
    #[derive(Debug, Clone, Copy)]
    enum Step {
        Cable(PolarityType),
        Panel(FaceAdapter, FaceAdapter, FiberMap),
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            prop_oneof![Just(PolarityType::TypeA), Just(PolarityType::TypeB),]
                .prop_map(Step::Cable),
            (
                prop_oneof![
                    Just(FaceAdapter::KeyUpKeyDown),
                    Just(FaceAdapter::KeyUpKeyUp)
                ],
                prop_oneof![
                    Just(FaceAdapter::KeyUpKeyDown),
                    Just(FaceAdapter::KeyUpKeyUp)
                ],
                prop_oneof![Just(FiberMap::Straight), Just(FiberMap::Crossed)],
            )
                .prop_map(|(a, b, m)| Step::Panel(a, b, m)),
        ]
    }

    proptest! {
        /// On a one-lane duplex face every map is a permutation of the two positions, so the
        /// composition along a path equals the product of the maps (here parity of swaps), and the
        /// trace says the link works exactly when that product is the swap.
        #[test]
        fn composition_equals_the_product_of_the_maps(steps in proptest::collection::vec(step(), 1..8)) {
            let lc = profile(ConnectorType::LcDuplex);
            let hops: Vec<Hop<'_>> = steps.iter().map(|s| match *s {
                Step::Cable(p) => cable(p, &lc, 0),
                Step::Panel(a, b, m) => Hop::Panel {
                    entry: &lc, exit: &lc, lane_in: 0, lane_out: 0,
                    adapter_in: Some(a), adapter_out: Some(b), map: Some(m),
                },
            }).collect();
            // The product, composed as functions on {0, 1} (never as a parity count).
            let mut product = [0u16, 1u16];
            for s in &steps {
                let apply = |p: u16| -> u16 {
                    match *s {
                        Step::Cable(t) => named_map(t, 2, p).unwrap(),
                        Step::Panel(a, b, m) => {
                            let inner = a.map(2, p);
                            let crossed = if m == FiberMap::Crossed { 1 - inner } else { inner };
                            b.map(2, crossed)
                        }
                    }
                };
                product = [apply(product[0]), apply(product[1])];
            }
            let walk = trace(&lc, 0, &hops).unwrap();
            prop_assert_eq!(*walk.transmit.last().unwrap(), product[0]);
            prop_assert_eq!(*walk.receive.last().unwrap(), product[1]);
            let works = product == [1, 0];
            prop_assert_eq!(walk.fault.is_none(), works);
        }
    }
}
