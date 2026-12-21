//! Exact per-net connectivity of routed copper.
//!
//! For each net, every pad, wire, via and plane of that net is a copper
//! item; two items join when they share a layer and their copper overlaps
//! exactly (see [`crate::geometry`]). A through-hole pad or via is one item
//! across all its layers. A net is connected when all its pins are in one
//! island. Only same-net copper is compared: shorts between nets and
//! clearance violations are DRC's job and are not checked.
//!
//! Planes are judged twice. Counting each plane's whole outline as copper
//! over-approximates the fill, so a net open even then is open. The
//! conservative fill of [`crate::plane_fill`] under-approximates it, so a
//! net connected that way is connected. A net between the two is
//! `plane_unproven`, never connected.

use std::collections::BTreeMap;

use crate::contract::{
    Connectivity, NetRoute, RouteResult, RoutedSegment, RoutedVia, RESULT_FORMAT,
};
use crate::geometry::{overlaps, Bounds, Shape};
use crate::plane_fill::{grown, PlaneFill, PlaneModel};
use crate::rules::measure_rules;
use crate::specctra::{
    absolute_shapes, mirror_layer, place_point, Dsn, LayerSel, Padstack, PinRef, Placement,
    RoutedCopper,
};
use crate::units::{path_length, Nm};
use crate::RouteError;

pub(crate) struct Item {
    /// Copper shapes by layer index.
    pub(crate) shapes: Vec<(usize, Shape)>,
    pub(crate) bounds: Bounds,
    pub(crate) pin: Option<PinRef>,
}

impl Item {
    fn new(shapes: Vec<(usize, Shape)>, pin: Option<PinRef>) -> Option<Item> {
        let bounds = shapes
            .iter()
            .map(|(_, s)| s.bounds())
            .reduce(|a, b| a.union(&b))?;
        Some(Item {
            shapes,
            bounds,
            pin,
        })
    }
}

struct UnionFind(Vec<usize>);

impl UnionFind {
    fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }

    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.0[ra] = rb;
        }
    }
}

fn layer_index(dsn: &Dsn, name: &str) -> Result<usize, RouteError> {
    dsn.layers
        .iter()
        .position(|l| l == name)
        .ok_or_else(|| RouteError::Parse(format!("layer '{name}' is not a board layer")))
}

/// Shapes of a padstack placed by `place`, expanded to layer indices.
fn padstack_shapes(
    dsn: &Dsn,
    padstack: &Padstack,
    back: bool,
    place: impl Fn(crate::units::Point) -> crate::units::Point,
) -> Result<Vec<(usize, Shape)>, RouteError> {
    let mut out = Vec::new();
    for (layer, local) in &padstack.shapes {
        let shapes = absolute_shapes(local, &place);
        match layer {
            LayerSel::All => {
                for index in 0..dsn.layers.len() {
                    out.extend(shapes.iter().cloned().map(|s| (index, s)));
                }
            }
            LayerSel::Named(name) => {
                let name = if back {
                    mirror_layer(name, &dsn.layers)
                } else {
                    name.clone()
                };
                let index = layer_index(dsn, &name)?;
                out.extend(shapes.into_iter().map(|s| (index, s)));
            }
        }
    }
    Ok(out)
}

fn pin_item(
    dsn: &Dsn,
    pin: &PinRef,
    placements: &BTreeMap<&str, &Placement>,
) -> Result<Item, RouteError> {
    let placement = placements
        .get(pin.component.as_str())
        .ok_or_else(|| RouteError::Parse(format!("pin {pin}: component is not placed")))?;
    let image = dsn.images.get(&placement.image).ok_or_else(|| {
        RouteError::Parse(format!("pin {pin}: image {} missing", placement.image))
    })?;
    let image_pin =
        image.pins.iter().find(|p| p.id == pin.pin).ok_or_else(|| {
            RouteError::Parse(format!("pin {pin}: not in image {}", placement.image))
        })?;
    let padstack = dsn.padstacks.get(&image_pin.padstack).ok_or_else(|| {
        RouteError::Parse(format!(
            "pin {pin}: padstack {} missing",
            image_pin.padstack
        ))
    })?;
    let shapes = padstack_shapes(dsn, padstack, placement.back, |p| {
        place_point(p, image_pin, placement)
    })?;
    Item::new(shapes, Some(pin.clone()))
        .ok_or_else(|| RouteError::Unsupported(format!("pin {pin}: padstack has no copper shapes")))
}

/// Analyze routed copper on a board with the default [`PlaneModel`]. `copper`
/// is usually an SES session, or the DSN's own `wiring` for a board routed
/// elsewhere.
pub fn analyze(
    dsn: &Dsn,
    copper: &RoutedCopper,
    board_sha256: &str,
) -> Result<RouteResult, RouteError> {
    analyze_with(dsn, copper, board_sha256, &PlaneModel::default())
}

struct NetCopper {
    items: Vec<Item>,
    segments: Vec<RoutedSegment>,
    vias: Vec<RoutedVia>,
    length: Nm,
}

/// [`analyze`] with an explicit plane fill model.
pub fn analyze_with(
    dsn: &Dsn,
    copper: &RoutedCopper,
    board_sha256: &str,
    model: &PlaneModel,
) -> Result<RouteResult, RouteError> {
    let placements: BTreeMap<&str, &Placement> = dsn
        .placements
        .iter()
        .map(|p| (p.reference.as_str(), p))
        .collect();
    let mut unsupported: Vec<String> = dsn.unsupported.clone();
    unsupported.extend(copper.unsupported.iter().cloned());

    let mut wires_by_net: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, wire) in copper.wires.iter().enumerate() {
        wires_by_net.entry(wire.net.as_str()).or_default().push(i);
    }
    let mut vias_by_net: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, via) in copper.vias.iter().enumerate() {
        vias_by_net.entry(via.net.as_str()).or_default().push(i);
    }
    for net in wires_by_net.keys().chain(vias_by_net.keys()) {
        if !dsn.nets.contains_key(*net) {
            unsupported.push(format!(
                "routed copper on net '{net}', which the board does not declare"
            ));
        }
    }
    unsupported.sort();
    unsupported.dedup();

    let mut built: Vec<(&String, &Vec<PinRef>, NetCopper)> = Vec::with_capacity(dsn.nets.len());
    for (name, pins) in &dsn.nets {
        let mut items = Vec::new();
        for pin in pins {
            items.push(pin_item(dsn, pin, &placements)?);
        }
        let mut segments = Vec::new();
        let mut length = Nm::ZERO;
        for &i in wires_by_net
            .get(name.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            let wire = &copper.wires[i];
            let layer = layer_index(dsn, &wire.layer)?;
            let shapes: Vec<(usize, Shape)> = if wire.points.len() == 1 {
                vec![(layer, Shape::circle(wire.points[0], wire.width))]
            } else {
                wire.points
                    .windows(2)
                    .map(|w| {
                        (
                            layer,
                            Shape::Capsule {
                                a: w[0],
                                b: w[1],
                                width: wire.width,
                            },
                        )
                    })
                    .collect()
            };
            for w in wire.points.windows(2) {
                segments.push(RoutedSegment {
                    layer: wire.layer.clone(),
                    a: w[0],
                    b: w[1],
                    width: Nm(wire.width),
                });
            }
            length = length
                .checked_add(path_length(&wire.points))
                .ok_or_else(|| RouteError::OutOfRange(format!("net {name} length overflows")))?;
            items.extend(Item::new(shapes, None));
        }
        let mut vias = Vec::new();
        for &i in vias_by_net
            .get(name.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            let via = &copper.vias[i];
            let padstack = copper
                .padstacks
                .get(&via.padstack)
                .or_else(|| dsn.padstacks.get(&via.padstack))
                .ok_or_else(|| {
                    RouteError::Parse(format!("via padstack '{}' is not declared", via.padstack))
                })?;
            let shapes = padstack_shapes(dsn, padstack, false, |p| {
                crate::units::Point::new(p.x + via.at.x, p.y + via.at.y)
            })?;
            let mut layers: Vec<usize> = shapes.iter().map(|(l, _)| *l).collect();
            layers.sort_unstable();
            layers.dedup();
            vias.push(RoutedVia {
                padstack: via.padstack.clone(),
                at: via.at,
                layers: layers.iter().map(|&l| dsn.layers[l].clone()).collect(),
            });
            items.extend(Item::new(shapes, None));
        }
        built.push((
            name,
            pins,
            NetCopper {
                items,
                segments,
                vias,
                length,
            },
        ));
    }

    // Conservative fill of each plane, against every other net's copper and
    // planes on its layer, grown by the board clearance.
    let plane_copper = if dsn.planes.is_empty() {
        Vec::new()
    } else {
        board_items(dsn, copper)?
    };
    let mut fills: Vec<Option<(usize, PlaneFill)>> = Vec::with_capacity(dsn.planes.len());
    for plane in &dsn.planes {
        let layer = layer_index(dsn, &plane.layer)?;
        let Some(clearance) = dsn.clearance else {
            fills.push(None);
            continue;
        };
        let mut obstacles: Vec<Shape> = Vec::new();
        for other in &plane_copper {
            if other.net != plane.net {
                for (other_layer, shape) in &other.item.shapes {
                    if *other_layer == layer {
                        obstacles.push(grown(shape, clearance));
                    }
                }
            }
        }
        for other in dsn
            .planes
            .iter()
            .filter(|o| o.net != plane.net && o.layer == plane.layer)
        {
            obstacles.push(grown(
                &Shape::Polygon {
                    points: other.points.clone(),
                    aperture: 0,
                },
                clearance,
            ));
        }
        fills.push(Some((
            layer,
            PlaneFill::compute(&plane.points, &obstacles, model),
        )));
    }

    let mut nets = Vec::with_capacity(built.len());
    for (name, pins, net) in built {
        let planes: Vec<usize> = (0..dsn.planes.len())
            .filter(|&i| dsn.planes[i].net == *name)
            .collect();
        let uses_plane = !planes.is_empty();
        let connectivity = if pins.len() < 2 {
            Connectivity::NoConnectionNeeded
        } else if !uses_plane {
            islands(&net.items, &[])
        } else {
            let mut optimistic: Vec<Item> = Vec::new();
            for &i in &planes {
                let layer = layer_index(dsn, &dsn.planes[i].layer)?;
                optimistic.extend(Item::new(
                    vec![(
                        layer,
                        Shape::Polygon {
                            points: dsn.planes[i].points.clone(),
                            aperture: 0,
                        },
                    )],
                    None,
                ));
            }
            let with_outline: Vec<&Item> = net.items.iter().chain(optimistic.iter()).collect();
            match islands_of(&with_outline, &[]) {
                Connectivity::Connected => {
                    // Group items by the plane components they provably join.
                    let mut groups: Vec<Vec<usize>> = Vec::new();
                    for &i in &planes {
                        let Some((layer, fill)) = &fills[i] else {
                            continue;
                        };
                        let mut by_component: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
                        for (index, item) in net.items.iter().enumerate() {
                            for (l, shape) in &item.shapes {
                                if l == layer {
                                    for label in fill.joined_by(shape) {
                                        by_component.entry(label).or_default().push(index);
                                    }
                                }
                            }
                        }
                        groups.extend(by_component.into_values());
                    }
                    match islands(&net.items, &groups) {
                        Connectivity::Open { islands, missing } => Connectivity::PlaneUnproven {
                            planes: planes
                                .iter()
                                .map(|&i| {
                                    format!("{} on {}", dsn.planes[i].net, dsn.planes[i].layer)
                                })
                                .collect(),
                            islands,
                            missing,
                            clearance: dsn.clearance.map(Nm),
                            min_width: Nm(model.min_width),
                        },
                        other => other,
                    }
                }
                open => open,
            }
        };
        nets.push(NetRoute {
            net: name.clone(),
            connectivity,
            routed_length: net.length,
            segments: net.segments,
            vias: net.vias,
            pathway_segments: Vec::new(),
            uses_plane,
        });
    }
    Ok(RouteResult {
        format: RESULT_FORMAT.into(),
        board_sha256: board_sha256.into(),
        nets,
        unsupported,
        unrouted: Vec::new(),
        rules: measure_rules(dsn, copper)?,
        provenance: None,
    })
}

/// One copper item on the board with its net (`""` for a pad on no net).
pub(crate) struct BoardItem {
    pub(crate) net: String,
    pub(crate) item: Item,
    /// Placement origin of a pad's part; `None` for routed copper.
    pub(crate) origin: Option<crate::units::Point>,
}

/// Every pad of every placed part, then every wire and via of `copper`.
/// Wires and vias whose padstack is unknown are skipped.
pub(crate) fn board_items(dsn: &Dsn, copper: &RoutedCopper) -> Result<Vec<BoardItem>, RouteError> {
    let placements: BTreeMap<&str, &Placement> = dsn
        .placements
        .iter()
        .map(|p| (p.reference.as_str(), p))
        .collect();
    let mut net_of: BTreeMap<PinRef, &str> = BTreeMap::new();
    for (name, pins) in &dsn.nets {
        for pin in pins {
            net_of.insert(pin.clone(), name.as_str());
        }
    }
    let mut items = Vec::new();
    for placement in &dsn.placements {
        let Some(image) = dsn.images.get(&placement.image) else {
            continue;
        };
        for image_pin in &image.pins {
            let pin = PinRef {
                component: placement.reference.clone(),
                pin: image_pin.id.clone(),
            };
            let item = pin_item(dsn, &pin, &placements)?;
            let net = net_of.get(&pin).copied().unwrap_or("").to_string();
            items.push(BoardItem {
                net,
                item,
                origin: Some(placement.at),
            });
        }
    }
    for wire in &copper.wires {
        let layer = layer_index(dsn, &wire.layer)?;
        let shapes: Vec<(usize, Shape)> = if wire.points.len() == 1 {
            vec![(layer, Shape::circle(wire.points[0], wire.width))]
        } else {
            wire.points
                .windows(2)
                .map(|w| {
                    (
                        layer,
                        Shape::Capsule {
                            a: w[0],
                            b: w[1],
                            width: wire.width,
                        },
                    )
                })
                .collect()
        };
        items.extend(Item::new(shapes, None).map(|item| BoardItem {
            net: wire.net.clone(),
            item,
            origin: None,
        }));
    }
    for via in &copper.vias {
        let Some(padstack) = copper
            .padstacks
            .get(&via.padstack)
            .or_else(|| dsn.padstacks.get(&via.padstack))
        else {
            continue;
        };
        let shapes = padstack_shapes(dsn, padstack, false, |p| {
            crate::units::Point::new(p.x + via.at.x, p.y + via.at.y)
        })?;
        items.extend(Item::new(shapes, None).map(|item| BoardItem {
            net: via.net.clone(),
            item,
            origin: None,
        }));
    }
    Ok(items)
}

/// A pin a track cannot leave: every straight exit of the board's default
/// width, kept the board clearance away from foreign copper, is blocked.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BlockedPin {
    pub pin: PinRef,
    pub net: String,
    /// Foreign nets whose copper blocks the exits (`(unconnected)` for pads on
    /// no net), sorted.
    pub blockers: Vec<String>,
}

/// Pre-route lint: pins of multi-pin nets that a track cannot leave.
///
/// For each pad shape of a pin not already touched by same-net copper, a
/// small maze search on a grid of a quarter track width looks for a path from
/// the pad either to a point at least one track width plus two clearances
/// beyond the pad, measured away from the part's origin (any direction for a
/// pad at the origin), or to a spot where the board's default via fits. A
/// grid cell is open when a track of the default width centered there keeps
/// the clearance from every other net's pad, wire and via on that layer; a
/// via fits when its largest pad keeps the clearance on every layer. Planes
/// are ignored (their fill makes room for vias), and vias inside the pad are
/// not tried.
pub fn blocked_pins(dsn: &Dsn, copper: &RoutedCopper) -> Result<Vec<BlockedPin>, RouteError> {
    let (Some(width), Some(clearance)) = (dsn.default_width, dsn.clearance) else {
        return Err(RouteError::Unsupported(
            "pin exit lint needs the board's default (rule (width N)) and (clearance N)".into(),
        ));
    };
    // Diameter of the default via's largest pad, if the board declares one.
    let via_diameter: Option<u64> = dsn
        .default_via
        .as_ref()
        .and_then(|name| dsn.padstacks.get(name))
        .and_then(|padstack| {
            padstack
                .shapes
                .iter()
                .flat_map(|(_, local)| absolute_shapes(local, |p| p))
                .map(|shape| {
                    let b = shape.bounds();
                    u64::try_from((b.max.x - b.min.x).max(b.max.y - b.min.y)).unwrap_or(u64::MAX)
                })
                .max()
        });
    let board = board_items(dsn, copper)?;
    let origin_of: BTreeMap<PinRef, crate::units::Point> = board
        .iter()
        .filter_map(|b| Some((b.item.pin.clone()?, b.origin?)))
        .collect();
    let items: Vec<(String, Item)> = board.into_iter().map(|b| (b.net, b.item)).collect();

    let mut blocked = Vec::new();
    for (index, (net, item)) in items.iter().enumerate() {
        let Some(pin) = &item.pin else { continue };
        if net.is_empty() || dsn.nets.get(net).is_none_or(|pins| pins.len() < 2) {
            continue;
        }
        let touches = |other: &Item| {
            item.bounds.overlaps(&other.bounds)
                && item.shapes.iter().any(|(li, si)| {
                    other
                        .shapes
                        .iter()
                        .any(|(lj, sj)| li == lj && overlaps(si, sj))
                })
        };
        // Already escaped: same-net routed copper touches the pad.
        if items
            .iter()
            .any(|(n, other)| n == net && other.pin.is_none() && touches(other))
        {
            continue;
        }
        let origin = origin_of.get(pin).copied();
        let mut blockers: Vec<String> = Vec::new();
        let mut exits = false;
        for (layer, shape) in &item.shapes {
            if escapes(
                shape,
                *layer,
                origin,
                net,
                index,
                &items,
                (width, clearance, via_diameter),
                &mut blockers,
            ) {
                exits = true;
                break;
            }
        }
        if !exits {
            blockers.sort();
            blocked.push(BlockedPin {
                pin: pin.clone(),
                net: net.clone(),
                blockers,
            });
        }
    }
    blocked.sort_by(|a, b| a.pin.cmp(&b.pin));
    Ok(blocked)
}

/// Whether a track can leave `pad` on `layer` (see [`blocked_pins`]).
#[allow(clippy::too_many_arguments)]
fn escapes(
    pad: &Shape,
    layer: usize,
    origin: Option<crate::units::Point>,
    net: &str,
    own: usize,
    items: &[(String, Item)],
    (width, clearance, via_diameter): (u64, u64, Option<u64>),
    blockers: &mut Vec<String>,
) -> bool {
    use crate::units::Point;
    let reach = i64::try_from(width + 2 * clearance).unwrap_or(i64::MAX / 4);
    let cell = i64::try_from((width / 4).max(1_000)).unwrap_or(1_000);
    let b = pad.bounds();
    let center = Point::new((b.min.x + b.max.x) / 2, (b.min.y + b.max.y) / 2);
    let half = (b.max.x - b.min.x).max(b.max.y - b.min.y) / 2;
    // Goal distance beyond the pad center, and the search window around it.
    let goal = half + reach;
    let span = goal + reach;
    let (x0, y0) = (center.x - span, center.y - span);
    let n = usize::try_from(2 * span / cell + 1).unwrap_or(0);
    let window = crate::geometry::Bounds {
        min: Point::new(x0 - reach, y0 - reach),
        max: Point::new(x0 + span * 2 + reach, y0 + span * 2 + reach),
    };
    let nearby: Vec<&(String, Item)> = items
        .iter()
        .enumerate()
        .filter(|(i, (other_net, other))| {
            *i != own && other_net != net && other.bounds.overlaps(&window)
        })
        .map(|(_, entry)| entry)
        .collect();
    let foreign: Vec<(&str, &Shape)> = nearby
        .iter()
        .flat_map(|(other_net, other)| {
            other
                .shapes
                .iter()
                .filter(move |(l, _)| *l == layer)
                .map(move |(_, s)| (other_net.as_str(), s))
        })
        .collect();
    let every_layer: Vec<&Shape> = nearby
        .iter()
        .flat_map(|(_, other)| other.shapes.iter().map(|(_, s)| s))
        .collect();
    let via_fits = |p: Point| {
        via_diameter.is_some_and(|d| {
            let via = Shape::circle(p, d + 2 * clearance);
            every_layer.iter().all(|s| !overlaps(&via, s))
        })
    };
    let away = origin.map_or((0i128, 0i128), |o| {
        (i128::from(center.x - o.x), i128::from(center.y - o.y))
    });
    let away_len2 = away.0 * away.0 + away.1 * away.1;
    let at = |i: usize| Point::new(x0 + cell * (i % n) as i64, y0 + cell * (i / n) as i64);
    let reached = |p: Point| {
        let (dx, dy) = (i128::from(p.x - center.x), i128::from(p.y - center.y));
        if away_len2 == 0 {
            dx.abs().max(dy.abs()) >= i128::from(goal)
        } else {
            // Projection onto the outward direction is at least `goal`.
            let dot = dx * away.0 + dy * away.1;
            dot > 0 && dot * dot >= i128::from(goal) * i128::from(goal) * away_len2
        }
    };
    let mut state = vec![0u8; n * n]; // 0 unknown, 1 open, 2 blocked, 3 visited
    let mut queue = std::collections::VecDeque::new();
    for (i, slot) in state.iter_mut().enumerate() {
        if overlaps(pad, &Shape::circle(at(i), 0)) {
            *slot = 3;
            queue.push_back(i);
        }
    }
    while let Some(i) = queue.pop_front() {
        let (c, r) = (i % n, i / n);
        let mut next = Vec::with_capacity(4);
        if c > 0 {
            next.push(i - 1);
        }
        if c + 1 < n {
            next.push(i + 1);
        }
        if r > 0 {
            next.push(i - n);
        }
        if r + 1 < n {
            next.push(i + n);
        }
        for j in next {
            if state[j] == 0 {
                let track = Shape::circle(at(j), width + 2 * clearance);
                let mut open = true;
                for (other_net, s) in &foreign {
                    if overlaps(&track, s) {
                        open = false;
                        let name = if other_net.is_empty() {
                            "(unconnected)"
                        } else {
                            other_net
                        };
                        if !blockers.iter().any(|b| b == name) {
                            blockers.push(name.to_string());
                        }
                        break;
                    }
                }
                state[j] = if open { 1 } else { 2 };
            }
            if state[j] == 1 {
                if reached(at(j)) || via_fits(at(j)) {
                    return true;
                }
                state[j] = 3;
                queue.push_back(j);
            }
        }
    }
    false
}

fn islands(items: &[Item], groups: &[Vec<usize>]) -> Connectivity {
    let refs: Vec<&Item> = items.iter().collect();
    islands_of(&refs, groups)
}

/// Islands of `items`; each of `groups` is additionally joined into one.
fn islands_of(items: &[&Item], groups: &[Vec<usize>]) -> Connectivity {
    let groups = pin_groups(items, groups);
    if groups.len() <= 1 {
        return Connectivity::Connected;
    }
    let mut islands = groups;
    islands.sort();
    let missing = islands.len() - 1;
    Connectivity::Open { islands, missing }
}

/// The pins of `items` grouped by the copper that joins them, each group
/// sorted; `groups` of item indices are additionally joined into one.
fn pin_groups(items: &[&Item], groups: &[Vec<usize>]) -> Vec<Vec<PinRef>> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|&i| items[i].bounds.min.x);
    let mut uf = UnionFind((0..items.len()).collect());
    for group in groups {
        for pair in group.windows(2) {
            uf.union(pair[0], pair[1]);
        }
    }
    for (pos, &i) in order.iter().enumerate() {
        for &j in &order[pos + 1..] {
            if items[j].bounds.min.x > items[i].bounds.max.x {
                break;
            }
            if !items[i].bounds.overlaps(&items[j].bounds) || uf.find(i) == uf.find(j) {
                continue;
            }
            let joined = items[i].shapes.iter().any(|(li, si)| {
                items[j]
                    .shapes
                    .iter()
                    .any(|(lj, sj)| li == lj && overlaps(si, sj))
            });
            if joined {
                uf.union(i, j);
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<PinRef>> = BTreeMap::new();
    for (i, item) in items.iter().enumerate() {
        if let Some(pin) = &item.pin {
            let root = uf.find(i);
            groups.entry(root).or_default().push(pin.clone());
        }
    }
    groups
        .into_values()
        .map(|mut g| {
            g.sort();
            g
        })
        .collect()
}

/// Which pins the board's copper joins, whatever nets the board names: every
/// pad of every placed part, wire and via is copper, and two touch when they
/// share a layer and overlap exactly. The result has one sorted group per
/// copper island that holds a pad (a lone pad is a group of one). Planes are
/// not copper here: their fill is not proven, so a connection that exists
/// only through a plane is not observed. This reads no netlist, so a board
/// whose netlist omits or invents a net observes the same copper.
pub fn copper_pin_islands(
    dsn: &Dsn,
    copper: &RoutedCopper,
) -> Result<Vec<Vec<PinRef>>, RouteError> {
    let board = board_items(dsn, copper)?;
    let items: Vec<&Item> = board.iter().map(|b| &b.item).collect();
    let mut groups = pin_groups(&items, &[]);
    groups.sort();
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::specctra::{parse_dsn, tests::SMALL_DSN};

    #[test]
    fn routed_net_is_connected_and_measured() {
        let dsn = parse_dsn(SMALL_DSN).unwrap();
        let result = analyze(&dsn, &dsn.wiring, "sha").unwrap();
        let sig = result.net("SIG").unwrap();
        assert_eq!(sig.connectivity, Connectivity::Connected);
        // 3500 um + 500 um.
        assert_eq!(sig.routed_length, Nm(4_000_000));
        let nc = result.net("N C").unwrap();
        assert_eq!(nc.connectivity, Connectivity::NoConnectionNeeded);
    }

    #[test]
    fn copper_islands_ignore_the_netlist() {
        let mut dsn = parse_dsn(SMALL_DSN).unwrap();
        let joined = |dsn: &Dsn| {
            copper_pin_islands(dsn, &dsn.wiring)
                .unwrap()
                .into_iter()
                .filter(|island| island.len() > 1)
                .collect::<Vec<_>>()
        };
        let with_netlist = joined(&dsn);
        assert!(!with_netlist.is_empty());
        // The same copper with no nets declared joins the same pins.
        dsn.nets.clear();
        assert_eq!(joined(&dsn), with_netlist);
        // No copper joins nothing.
        let none = copper_pin_islands(&dsn, &RoutedCopper::default()).unwrap();
        assert!(none.iter().all(|island| island.len() == 1));
    }

    #[test]
    fn unrouted_net_is_open_with_islands() {
        let dsn = parse_dsn(SMALL_DSN).unwrap();
        let none = RoutedCopper::default();
        let result = analyze(&dsn, &none, "sha").unwrap();
        match &result.net("SIG").unwrap().connectivity {
            Connectivity::Open { islands, missing } => {
                assert_eq!(*missing, 1);
                assert_eq!(islands.len(), 2);
            }
            other => panic!("expected open, got {other:?}"),
        }
        assert_eq!(result.missing_connections(), 2);
    }

    #[test]
    fn wire_stopping_short_of_the_pad_is_open() {
        // R2 pin 1 sits at (5000, -1500) um; its rotated 500 x 600 um pad
        // spans x 4700..5300. A 200 um wire ending at x = 4000 stays clear.
        let text = SMALL_DSN.replace("5000 -1000  5000 -1500", "4000 -1000");
        let dsn = parse_dsn(&text).unwrap();
        let result = analyze(&dsn, &dsn.wiring, "sha").unwrap();
        assert!(matches!(
            result.net("SIG").unwrap().connectivity,
            Connectivity::Open { .. }
        ));
    }

    fn with_clearance(text: &str) -> String {
        text.replace(
            "    (layer F.Cu (type signal))",
            "    (rule (width 200) (clearance 200) (clearance 50 (type smd_smd)))\n    (layer F.Cu (type signal))",
        )
    }

    #[test]
    fn plane_joins_through_hole_pins() {
        // GND: R1-1 is an F.Cu SMD pad (not on the plane layer); TP1-1 is a
        // through-hole pad inside the In1.Cu plane. Without a via from R1-1
        // the net stays open; a via on R1-1 into the plane closes it.
        let dsn = parse_dsn(&with_clearance(SMALL_DSN)).unwrap();
        assert_eq!(dsn.clearance, Some(200_000));
        let open = analyze(&dsn, &RoutedCopper::default(), "sha").unwrap();
        assert!(matches!(
            open.net("GND").unwrap().connectivity,
            Connectivity::Open { .. }
        ));
        let mut copper = RoutedCopper::default();
        copper.vias.push(crate::specctra::Via {
            net: "GND".into(),
            padstack: "Via[0-2]_600:300_um".into(),
            at: crate::units::Point::new(500_000, -1_000_000),
            route_type: None,
        });
        let closed = analyze(&dsn, &copper, "sha").unwrap();
        let gnd = closed.net("GND").unwrap();
        assert_eq!(gnd.connectivity, Connectivity::Connected);
        assert!(gnd.uses_plane);
    }

    #[test]
    fn plane_without_a_declared_clearance_is_unproven_not_connected() {
        let dsn = parse_dsn(SMALL_DSN).unwrap();
        assert_eq!(dsn.clearance, None);
        let mut copper = RoutedCopper::default();
        copper.vias.push(crate::specctra::Via {
            net: "GND".into(),
            padstack: "Via[0-2]_600:300_um".into(),
            at: crate::units::Point::new(500_000, -1_000_000),
            route_type: None,
        });
        let result = analyze(&dsn, &copper, "sha").unwrap();
        assert!(matches!(
            result.net("GND").unwrap().connectivity,
            Connectivity::PlaneUnproven {
                clearance: None,
                ..
            }
        ));
    }

    #[test]
    fn foreign_via_cutting_a_plane_neck_makes_the_net_unproven() {
        // Replace the GND plane with two pads joined by a 1.1 mm arm; a
        // foreign via (net SIG) in the arm cuts it, as on the q4_16 rev B
        // 3V3_Q0 plane. Counting the outline would call GND connected.
        let text = with_clearance(SMALL_DSN).replace(
            "(plane GND (polygon In1.Cu 0  0 0  10000 0  10000 -10000  0 -10000))",
            "(plane GND (polygon In1.Cu 0  0 0  2000 0  2000 -4450  8000 -4450  8000 0  10000 0  10000 -10000  8000 -10000  8000 -5550  2000 -5550  2000 -10000  0 -10000))",
        );
        let dsn = parse_dsn(&text).unwrap();
        let gnd_via = |x| crate::specctra::Via {
            net: "GND".into(),
            padstack: "Via[0-2]_600:300_um".into(),
            at: crate::units::Point::new(x, -1_000_000),
            route_type: None,
        };
        let mut copper = RoutedCopper::default();
        copper.vias.push(gnd_via(500_000));
        let whole = analyze(&dsn, &copper, "sha").unwrap();
        let state = &whole.net("GND").unwrap().connectivity;
        assert_eq!(
            state,
            &Connectivity::Connected,
            "the uncut 1.1 mm neck carries GND"
        );
        // Unassigned pads still occupy copper. Place a plated test point in
        // the neck, then compare the same placement with top-layer-only copper.
        let nc_pad = text.replace(
            "(place TP1 8000 -8000 back 0)",
            "(place TP1 8000 -8000 back 0) (place NC1 5000 -5000 front 0)",
        );
        let with_pad = analyze(&parse_dsn(&nc_pad).unwrap(), &copper, "sha").unwrap();
        assert!(matches!(&with_pad.net("GND").unwrap().connectivity,
            Connectivity::PlaneUnproven { islands, .. } if islands.len() == 2));
        let surface_pad = text.replace(
            "(place R1 1000 -1000 front 0)",
            "(place R1 1000 -1000 front 0) (place NC1 5500 -5000 front 0)",
        );
        let other_layer = analyze(&parse_dsn(&surface_pad).unwrap(), &copper, "sha").unwrap();
        assert_eq!(
            other_layer.net("GND").unwrap().connectivity,
            Connectivity::Connected
        );
        let mut cut = copper.clone();
        cut.vias.push(crate::specctra::Via {
            net: "SIG".into(),
            padstack: "Via[0-2]_600:300_um".into(),
            at: crate::units::Point::new(5_000_000, -5_000_000),
            route_type: None,
        });
        let result = analyze(&dsn, &cut, "sha").unwrap();
        match &result.net("GND").unwrap().connectivity {
            Connectivity::PlaneUnproven {
                planes, islands, ..
            } => {
                assert_eq!(planes, &vec!["GND on In1.Cu".to_string()]);
                assert_eq!(islands.len(), 2);
            }
            other => panic!("expected unproven, got {other:?} (uncut: {state:?})"),
        }
    }

    #[test]
    fn lint_names_a_pin_boxed_in_by_foreign_copper() {
        // R1-1 (GND) at (500, -1000) um. Ring it with SIG copper: a square of
        // 200 um track 400 um around the pad leaves no exit and no via room.
        let dsn = parse_dsn(&with_clearance(SMALL_DSN)).unwrap();
        assert!(blocked_pins(&dsn, &RoutedCopper::default())
            .unwrap()
            .is_empty());
        let mut copper = RoutedCopper::default();
        let ring = [
            (-200_000, -100_000),
            (1_200_000, -100_000),
            (1_200_000, -1_900_000),
            (-200_000, -1_900_000),
            (-200_000, -100_000),
        ];
        copper.wires.push(crate::specctra::Wire {
            net: "SIG".into(),
            layer: "F.Cu".into(),
            width: 200_000,
            points: ring
                .iter()
                .map(|&(x, y)| crate::units::Point::new(x, y))
                .collect(),
            route_type: None,
        });
        let blocked = blocked_pins(&dsn, &copper).unwrap();
        let names: Vec<String> = blocked.iter().map(|b| b.pin.to_string()).collect();
        assert!(names.contains(&"R1-1".to_string()), "{blocked:?}");
        let r1 = blocked
            .iter()
            .find(|b| b.pin.to_string() == "R1-1")
            .unwrap();
        assert_eq!(r1.net, "GND");
        assert!(r1.blockers.contains(&"SIG".to_string()), "{r1:?}");
    }

    #[test]
    fn lint_needs_the_board_rules() {
        let dsn = parse_dsn(SMALL_DSN).unwrap();
        assert!(blocked_pins(&dsn, &RoutedCopper::default()).is_err());
    }
}
