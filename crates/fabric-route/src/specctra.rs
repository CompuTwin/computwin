//! Specctra DSN (board) and SES (Freerouting session) readers.
//!
//! DSN coordinates are decimals in the file's `(unit ...)`; SES coordinates
//! are integers in its `(resolution <unit> <n>)` steps. Both convert to exact
//! integer nanometers or fail; nothing is rounded. The DSN `resolution` is
//! recorded but not enforced: KiCad writes values finer than it.
//!
//! Supported: layers, padstacks with `circle`, `rect`, `polygon` and `path`
//! shapes, images with pins (optionally `rotate`d), component placement on
//! the front or back at multiples of 90 degrees, nets with pins, planes, and
//! wires (`path`) and vias in DSN `wiring` and SES `network_out`.
//! Unsupported (reported, never silently dropped): arc shapes (`qarc`),
//! rotations that are not multiples of 90 degrees, and wire polygons.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::geometry::Shape;
use crate::sexpr::{self, Sexp};
use crate::units::{bounded, decimal_to_nm, unit_nanometers, Point};
use crate::RouteError;

/// Converts source numbers to nanometers: value * numerator / denominator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scale {
    pub numerator: u64,
    pub denominator: u64,
}

impl Scale {
    fn nm(&self, text: &str) -> Result<i64, RouteError> {
        decimal_to_nm(text, self.numerator, self.denominator)
    }

    fn width(&self, text: &str) -> Result<u64, RouteError> {
        let v = self.nm(text)?;
        u64::try_from(v).map_err(|_| RouteError::Parse(format!("negative width '{text}'")))
    }

    fn point(&self, x: &str, y: &str) -> Result<Point, RouteError> {
        bounded(Point::new(self.nm(x)?, self.nm(y)?))
    }

    fn points(&self, values: &[&str]) -> Result<Vec<Point>, RouteError> {
        if !values.len().is_multiple_of(2) {
            return Err(RouteError::Parse(format!(
                "odd number of coordinates: {}",
                values.join(" ")
            )));
        }
        values
            .chunks(2)
            .map(|pair| self.point(pair[0], pair[1]))
            .collect()
    }
}

/// Which copper layers a padstack shape occupies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerSel {
    Named(String),
    /// `signal` or `*`: every copper layer.
    All,
}

/// A padstack shape in padstack-local coordinates (nm).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalShape {
    Circle { diameter: u64, center: Point },
    Rect { a: Point, b: Point },
    Polygon { aperture: u64, points: Vec<Point> },
    Path { width: u64, points: Vec<Point> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Padstack {
    pub shapes: Vec<(LayerSel, LocalShape)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePin {
    pub padstack: String,
    pub id: String,
    pub at: Point,
    /// Counterclockwise quarter turns.
    pub quarter_turns: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub pins: Vec<ImagePin>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub reference: String,
    pub image: String,
    pub at: Point,
    pub back: bool,
    pub quarter_turns: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PinRef {
    pub component: String,
    pub pin: String,
}

impl std::fmt::Display for PinRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}-{}", self.component, self.pin)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plane {
    pub net: String,
    pub layer: String,
    pub points: Vec<Point>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wire {
    pub net: String,
    pub layer: String,
    pub width: u64,
    pub points: Vec<Point>,
    /// Specctra `(type ...)`: `fix` and `protect` copper is kept by the
    /// router; `normal` and `route` copper may be ripped up and rerouted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Via {
    pub net: String,
    pub padstack: String,
    pub at: Point,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_type: Option<String>,
}

/// Routed copper from a DSN `wiring` section or an SES `network_out`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoutedCopper {
    pub wires: Vec<Wire>,
    pub vias: Vec<Via>,
    /// Via padstacks declared by the session (SES `library_out`).
    pub padstacks: BTreeMap<String, Padstack>,
    /// Items that could not be represented exactly, by description.
    pub unsupported: Vec<String>,
}

/// Track width and clearance a net class sets (nm), each optional.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NetRule {
    pub width: Option<u64>,
    pub clearance: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dsn {
    /// Copper layers in stack order.
    pub layers: Vec<String>,
    pub padstacks: BTreeMap<String, Padstack>,
    pub images: BTreeMap<String, Image>,
    pub placements: Vec<Placement>,
    pub nets: BTreeMap<String, Vec<PinRef>>,
    pub planes: Vec<Plane>,
    /// The largest general clearance (nm) any `(rule (clearance N))` declares,
    /// board-wide or per net class. Typed clearances such as `smd_smd` are
    /// ignored. Plane fill is modeled with this clearance; `None` when the
    /// board declares none.
    pub clearance: Option<u64>,
    /// Default track width (nm) from the structure's own `(rule (width N))`.
    pub default_width: Option<u64>,
    /// The structure's default via padstack, `(via "NAME" ...)`.
    pub default_via: Option<String>,
    /// The structure's own untyped `(rule (clearance N))`.
    pub default_clearance: Option<u64>,
    /// Rules a network `(class ...)` sets for its nets. A net in no class, or
    /// a class rule that omits a value, falls back to the structure rule.
    pub net_rules: BTreeMap<String, NetRule>,
    pub wiring: RoutedCopper,
    pub unsupported: Vec<String>,
}

fn atoms(list: &Sexp) -> Vec<&str> {
    list.atoms().collect()
}

fn require<'a>(node: &'a Sexp, name: &str, context: &str) -> Result<&'a Sexp, RouteError> {
    node.child(name)
        .ok_or_else(|| RouteError::Parse(format!("{context} has no ({name} ...) section")))
}

/// Parse an angle in degrees that must be a multiple of 90.
fn quarter_turns(text: &str) -> Result<u8, RouteError> {
    // Degrees are exact decimals; scale by 1 to reuse the exact parser.
    let degrees = decimal_to_nm(text, 1, 1).map_err(|_| {
        RouteError::Unsupported(format!(
            "rotation {text} degrees is not a multiple of 90 degrees"
        ))
    })?;
    if degrees % 90 != 0 {
        return Err(RouteError::Unsupported(format!(
            "rotation {text} degrees is not a multiple of 90 degrees"
        )));
    }
    Ok(((degrees / 90).rem_euclid(4)) as u8)
}

fn parse_shape(node: &Sexp, scale: &Scale) -> Result<(LayerSel, LocalShape), RouteError> {
    let kind = node.head().unwrap_or_default();
    let args = atoms(node);
    let layer_of = |name: &str| {
        if name == "signal" || name == "*" {
            LayerSel::All
        } else {
            LayerSel::Named(name.to_string())
        }
    };
    let short = || RouteError::Parse(format!("short ({kind} ...) shape"));
    match kind {
        "circle" => {
            let layer = args.first().ok_or_else(short)?;
            let diameter = scale.width(args.get(1).ok_or_else(short)?)?;
            let center = match (args.get(2), args.get(3)) {
                (Some(x), Some(y)) => scale.point(x, y)?,
                _ => Point::new(0, 0),
            };
            Ok((layer_of(layer), LocalShape::Circle { diameter, center }))
        }
        "rect" => {
            if args.len() < 5 {
                return Err(short());
            }
            Ok((
                layer_of(args[0]),
                LocalShape::Rect {
                    a: scale.point(args[1], args[2])?,
                    b: scale.point(args[3], args[4])?,
                },
            ))
        }
        "polygon" => {
            if args.len() < 2 {
                return Err(short());
            }
            Ok((
                layer_of(args[0]),
                LocalShape::Polygon {
                    aperture: scale.width(args[1])?,
                    points: scale.points(&args[2..])?,
                },
            ))
        }
        "path" => {
            if args.len() < 4 {
                return Err(short());
            }
            Ok((
                layer_of(args[0]),
                LocalShape::Path {
                    width: scale.width(args[1])?,
                    points: scale.points(&args[2..])?,
                },
            ))
        }
        other => Err(RouteError::Unsupported(format!("padstack shape '{other}'"))),
    }
}

fn parse_padstack(node: &Sexp, scale: &Scale) -> Result<(String, Padstack), RouteError> {
    let name = node
        .args()
        .first()
        .and_then(Sexp::atom)
        .ok_or_else(|| RouteError::Parse("padstack without a name".into()))?
        .to_string();
    let mut shapes = Vec::new();
    for shape in node.children("shape") {
        let inner = shape
            .args()
            .first()
            .ok_or_else(|| RouteError::Parse(format!("empty shape in padstack {name}")))?;
        shapes.push(parse_shape(inner, scale).map_err(|e| match e {
            RouteError::Unsupported(m) => {
                RouteError::Unsupported(format!("{m} in padstack {name}"))
            }
            other => other,
        })?);
    }
    Ok((name, Padstack { shapes }))
}

/// A wire is skipped (and counted) when it has no path or no net.
enum WireRead {
    Wire(Wire),
    NoPath,
    NoNet,
}

fn parse_wire(
    node: &Sexp,
    scale: &Scale,
    default_net: Option<&str>,
) -> Result<WireRead, RouteError> {
    let Some(path) = node.child("path") else {
        return Ok(WireRead::NoPath);
    };
    let args = atoms(path);
    // A single-point path is a dot of copper (zero length), which
    // Freerouting writes; connectivity treats it as a circle.
    if args.len() < 4 {
        return Err(RouteError::Parse("wire path without a point".into()));
    }
    let Some(net) = node
        .child("net")
        .and_then(|n| n.args().first())
        .and_then(Sexp::atom)
        .or(default_net)
    else {
        return Ok(WireRead::NoNet);
    };
    Ok(WireRead::Wire(Wire {
        net: net.to_string(),
        layer: args[0].to_string(),
        width: scale.width(args[1])?,
        points: scale.points(&args[2..])?,
        route_type: route_type(node),
    }))
}

fn parse_via(
    node: &Sexp,
    scale: &Scale,
    default_net: Option<&str>,
) -> Result<Option<Via>, RouteError> {
    let args = atoms(node);
    if args.len() < 3 {
        return Err(RouteError::Parse("short (via ...)".into()));
    }
    let Some(net) = node
        .child("net")
        .and_then(|n| n.args().first())
        .and_then(Sexp::atom)
        .or(default_net)
    else {
        return Ok(None);
    };
    Ok(Some(Via {
        net: net.to_string(),
        padstack: args[0].to_string(),
        at: scale.point(args[1], args[2])?,
        route_type: route_type(node),
    }))
}

fn route_type(node: &Sexp) -> Option<String> {
    node.child("type")
        .and_then(|t| t.atoms().next())
        .map(str::to_string)
}

fn kept_by_router(route_type: &Option<String>) -> bool {
    matches!(route_type.as_deref(), Some("fix" | "protect"))
}

/// Parse a KiCad-exported Specctra DSN board.
pub fn parse_dsn(text: &str) -> Result<Dsn, RouteError> {
    let root = sexpr::parse(text)?;
    if root.head() != Some("pcb") {
        return Err(RouteError::Parse(
            "DSN does not start with (pcb ...)".into(),
        ));
    }
    let unit = root
        .child("unit")
        .and_then(|u| u.atoms().next())
        .or_else(|| root.child("resolution").and_then(|r| r.atoms().next()))
        .unwrap_or("inch");
    let scale = Scale {
        numerator: unit_nanometers(unit)?,
        denominator: 1,
    };
    let mut unsupported = Vec::new();

    let structure = require(&root, "structure", "DSN")?;
    let layers: Vec<String> = structure
        .children("layer")
        .filter_map(|l| l.args().first().and_then(Sexp::atom).map(str::to_string))
        .collect();
    if layers.is_empty() {
        return Err(RouteError::Parse("DSN structure declares no layers".into()));
    }
    let mut planes = Vec::new();
    for plane in structure.children("plane") {
        let net = plane
            .args()
            .first()
            .and_then(Sexp::atom)
            .unwrap_or_default();
        match plane.child("polygon") {
            Some(poly) => {
                let args = atoms(poly);
                if args.len() < 4 {
                    return Err(RouteError::Parse(format!("short plane polygon for {net}")));
                }
                planes.push(Plane {
                    net: net.to_string(),
                    layer: args[0].to_string(),
                    points: scale.points(&args[2..])?,
                });
            }
            None => unsupported.push(format!("plane {net}: only polygon outlines are supported")),
        }
    }

    let library = require(&root, "library", "DSN")?;
    let mut padstacks = BTreeMap::new();
    for node in library.children("padstack") {
        match parse_padstack(node, &scale) {
            Ok((name, ps)) => {
                padstacks.insert(name, ps);
            }
            Err(RouteError::Unsupported(m)) => unsupported.push(m),
            Err(e) => return Err(e),
        }
    }
    let mut images = BTreeMap::new();
    for node in library.children("image") {
        let name = node
            .args()
            .first()
            .and_then(Sexp::atom)
            .ok_or_else(|| RouteError::Parse("image without a name".into()))?;
        let mut pins = Vec::new();
        for pin in node.children("pin") {
            let args = atoms(pin);
            if args.len() < 4 {
                return Err(RouteError::Parse(format!("short pin in image {name}")));
            }
            let turns = match pin.child("rotate").and_then(|r| r.atoms().next()) {
                Some(angle) => quarter_turns(angle)?,
                None => 0,
            };
            pins.push(ImagePin {
                padstack: args[0].to_string(),
                id: args[1].to_string(),
                at: scale.point(args[2], args[3])?,
                quarter_turns: turns,
            });
        }
        images.insert(name.to_string(), Image { pins });
    }

    let mut placements = Vec::new();
    if let Some(placement) = root.child("placement") {
        for component in placement.children("component") {
            let image = component
                .args()
                .first()
                .and_then(Sexp::atom)
                .unwrap_or_default();
            for place in component.children("place") {
                let args = atoms(place);
                if args.len() < 5 {
                    unsupported.push(format!(
                        "component {} has no fixed placement",
                        args.first().unwrap_or(&"?")
                    ));
                    continue;
                }
                placements.push(Placement {
                    reference: args[0].to_string(),
                    image: image.to_string(),
                    at: scale.point(args[1], args[2])?,
                    back: args[3] == "back",
                    quarter_turns: quarter_turns(args[4])?,
                });
            }
        }
    }

    let network = require(&root, "network", "DSN")?;
    let components: BTreeMap<&str, &str> = placements
        .iter()
        .map(|p| (p.reference.as_str(), p.image.as_str()))
        .collect();
    let mut nets = BTreeMap::new();
    for net in network.children("net") {
        let name = net
            .args()
            .first()
            .and_then(Sexp::atom)
            .ok_or_else(|| RouteError::Parse("net without a name".into()))?;
        let mut pins = Vec::new();
        if let Some(list) = net.child("pins") {
            for text in list.atoms() {
                pins.push(resolve_pin(text, &components, &images)?);
            }
        }
        nets.insert(name.to_string(), pins);
    }

    let mut wiring = RoutedCopper::default();
    if let Some(section) = root.child("wiring") {
        read_copper(section.args(), &scale, None, &mut wiring)?;
    }

    let default_rule = rule_values(structure, &scale)?;
    let mut net_rules = BTreeMap::new();
    for class in network.children("class") {
        let rule = rule_values(class, &scale)?;
        // Class members are the atoms after the class name.
        for net in class.atoms().skip(1) {
            net_rules.insert(net.trim_matches('"').to_string(), rule);
        }
    }
    Ok(Dsn {
        layers,
        padstacks,
        images,
        placements,
        nets,
        planes,
        clearance: largest_clearance(&root, &scale)?,
        default_width: default_rule.width,
        default_clearance: default_rule.clearance,
        net_rules,
        default_via: structure
            .child("via")
            .and_then(|via| via.atoms().next())
            .map(|name| name.trim_matches('"').to_string()),
        wiring,
        unsupported,
    })
}

/// The first `(width N)` and untyped `(clearance N)` in `node`'s own
/// `(rule ...)` children.
fn rule_values(node: &Sexp, scale: &Scale) -> Result<NetRule, RouteError> {
    let mut out = NetRule::default();
    for rule in node.children("rule") {
        if out.width.is_none() {
            if let Some(value) = rule.child("width").and_then(|w| w.atoms().next()) {
                out.width = Some(scale.width(value)?);
            }
        }
        if out.clearance.is_none() {
            if let Some(value) = rule
                .children("clearance")
                .filter(|c| c.child("type").is_none())
                .find_map(|c| c.atoms().next())
            {
                out.clearance = Some(scale.width(value)?);
            }
        }
    }
    Ok(out)
}

impl Dsn {
    /// The track width and clearance that apply to `net`: its class's
    /// values, else the structure's.
    pub fn rule_for(&self, net: &str) -> NetRule {
        let class = self.net_rules.get(net).copied().unwrap_or_default();
        NetRule {
            width: class.width.or(self.default_width),
            clearance: class.clearance.or(self.default_clearance),
        }
    }
}

/// The largest untyped `(clearance N)` inside any `(rule ...)`.
fn largest_clearance(node: &Sexp, scale: &Scale) -> Result<Option<u64>, RouteError> {
    let mut best: Option<u64> = None;
    if node.head() == Some("rule") {
        for clearance in node.children("clearance") {
            if clearance.child("type").is_some() {
                continue;
            }
            if let Some(value) = clearance.atoms().next() {
                let value = scale.width(value)?;
                best = Some(best.map_or(value, |b| b.max(value)));
            }
        }
    }
    for child in node.list().unwrap_or(&[]) {
        if let Some(value) = largest_clearance(child, scale)? {
            best = Some(best.map_or(value, |b| b.max(value)));
        }
    }
    Ok(best)
}

/// Split `REF-PIN` where either part may contain `-`: choose the placed
/// component whose image has that pin id.
fn resolve_pin(
    text: &str,
    components: &BTreeMap<&str, &str>,
    images: &BTreeMap<String, Image>,
) -> Result<PinRef, RouteError> {
    for (index, _) in text.match_indices('-') {
        let (reference, pin) = (&text[..index], &text[index + 1..]);
        if let Some(image) = components.get(reference).and_then(|name| images.get(*name)) {
            if image.pins.iter().any(|p| p.id == pin) {
                return Ok(PinRef {
                    component: reference.to_string(),
                    pin: pin.to_string(),
                });
            }
        }
    }
    Err(RouteError::Parse(format!(
        "net pin '{text}' does not name a placed component pin"
    )))
}

fn read_copper(
    items: &[Sexp],
    scale: &Scale,
    net: Option<&str>,
    out: &mut RoutedCopper,
) -> Result<(), RouteError> {
    let (mut no_path, mut no_net, mut no_net_vias) = (0usize, 0usize, 0usize);
    for item in items {
        match item.head() {
            Some("wire") => match parse_wire(item, scale, net)? {
                WireRead::Wire(wire) => out.wires.push(wire),
                WireRead::NoPath => no_path += 1,
                WireRead::NoNet => no_net += 1,
            },
            Some("via") => match parse_via(item, scale, net)? {
                Some(via) => out.vias.push(via),
                None => no_net_vias += 1,
            },
            _ => {}
        }
    }
    if no_path > 0 {
        out.unsupported.push(format!(
            "{no_path} wire(s) without a path (for example polygons) on net {} were ignored",
            net.unwrap_or("(wiring)")
        ));
    }
    if no_net > 0 {
        out.unsupported.push(format!(
            "{no_net} wire(s) without a net were ignored; their copper is not counted"
        ));
    }
    if no_net_vias > 0 {
        out.unsupported.push(format!(
            "{no_net_vias} via(s) without a net were ignored; their copper is not counted"
        ));
    }
    Ok(())
}

impl RoutedCopper {
    /// Copper the router does not change: `fix` and `protect` wires and
    /// vias. Freerouting leaves these out of its session, while `normal`
    /// board copper may be ripped up and comes back in the session if kept.
    pub fn kept_by_router(&self) -> RoutedCopper {
        RoutedCopper {
            wires: self
                .wires
                .iter()
                .filter(|w| kept_by_router(&w.route_type))
                .cloned()
                .collect(),
            vias: self
                .vias
                .iter()
                .filter(|v| kept_by_router(&v.route_type))
                .cloned()
                .collect(),
            padstacks: self.padstacks.clone(),
            unsupported: self.unsupported.clone(),
        }
    }

    /// Combine two copper sources. Items with the same geometry (net,
    /// layer, width and points; or net, padstack and position) are kept
    /// once, whatever their route type, so lengths are not doubled.
    pub fn merged(&self, other: &RoutedCopper) -> RoutedCopper {
        let mut out = self.clone();
        let mut duplicates = 0usize;
        let same_wire = |a: &Wire, b: &Wire| {
            a.net == b.net
                && a.layer == b.layer
                && a.width == b.width
                && (a.points == b.points
                    || (a.points.len() == b.points.len()
                        && a.points.iter().eq(b.points.iter().rev())))
        };
        let same_via =
            |a: &Via, b: &Via| a.net == b.net && a.padstack == b.padstack && a.at == b.at;
        for wire in &other.wires {
            if out.wires.iter().any(|w| same_wire(w, wire)) {
                duplicates += 1;
            } else {
                out.wires.push(wire.clone());
            }
        }
        for via in &other.vias {
            if out.vias.iter().any(|v| same_via(v, via)) {
                duplicates += 1;
            } else {
                out.vias.push(via.clone());
            }
        }
        for (name, padstack) in &other.padstacks {
            out.padstacks
                .entry(name.clone())
                .or_insert_with(|| padstack.clone());
        }
        out.unsupported.extend(other.unsupported.iter().cloned());
        if duplicates > 0 {
            out.unsupported.push(format!(
                "{duplicates} copper item(s) appeared in both sources and were counted once"
            ));
        }
        out
    }
}

/// Parse a Freerouting SES session. Coordinates use the session's resolution.
pub fn parse_ses(text: &str) -> Result<RoutedCopper, RouteError> {
    let root = sexpr::parse(text)?;
    if root.head() != Some("session") {
        return Err(RouteError::Parse(
            "SES does not start with (session ...)".into(),
        ));
    }
    let routes = require(&root, "routes", "SES")?;
    let resolution = require(routes, "resolution", "SES routes")?;
    let args = atoms(resolution);
    if args.len() < 2 {
        return Err(RouteError::Parse("short SES (resolution ...)".into()));
    }
    let steps: u64 = args[1]
        .parse()
        .map_err(|_| RouteError::Parse(format!("invalid SES resolution '{}'", args[1])))?;
    if steps == 0 {
        return Err(RouteError::Parse("SES resolution of zero".into()));
    }
    let scale = Scale {
        numerator: unit_nanometers(args[0])?,
        denominator: steps,
    };
    let mut out = RoutedCopper::default();
    if let Some(library) = routes.child("library_out") {
        for node in library.children("padstack") {
            match parse_padstack(node, &scale) {
                Ok((name, ps)) => {
                    out.padstacks.insert(name, ps);
                }
                Err(RouteError::Unsupported(m)) => out.unsupported.push(m),
                Err(e) => return Err(e),
            }
        }
    }
    if let Some(network) = routes.child("network_out") {
        for net in network.children("net") {
            let name = net.args().first().and_then(Sexp::atom).unwrap_or_default();
            read_copper(net.args(), &scale, Some(name), &mut out)?;
        }
    }
    Ok(out)
}

/// Place a padstack-local point: pin rotation and offset, then the
/// component's back-side mirror (about the image's y axis), rotation and
/// placement. The back-side order (mirror, then rotate) follows the Specctra
/// convention but has not been confirmed against a routed board with
/// back-side parts; none of the reference boards has routed copper on one.
pub fn place_point(local: Point, pin: &ImagePin, placement: &Placement) -> Point {
    let mut p = rotate(local, pin.quarter_turns);
    p = Point::new(p.x + pin.at.x, p.y + pin.at.y);
    if placement.back {
        p = Point::new(-p.x, p.y);
    }
    p = rotate(p, placement.quarter_turns);
    Point::new(p.x + placement.at.x, p.y + placement.at.y)
}

fn rotate(p: Point, quarter_turns: u8) -> Point {
    match quarter_turns % 4 {
        0 => p,
        1 => Point::new(-p.y, p.x),
        2 => Point::new(-p.x, -p.y),
        _ => Point::new(p.y, -p.x),
    }
}

/// Mirror a layer for a back-side component: index `i` becomes `n - 1 - i`.
pub fn mirror_layer(layer: &str, layers: &[String]) -> String {
    match layers.iter().position(|l| l == layer) {
        Some(i) => layers[layers.len() - 1 - i].clone(),
        None => layer.to_string(),
    }
}

/// Convert a local padstack shape to absolute copper shapes using `place`.
pub fn absolute_shapes(local: &LocalShape, place: impl Fn(Point) -> Point) -> Vec<Shape> {
    match local {
        LocalShape::Circle { diameter, center } => vec![Shape::circle(place(*center), *diameter)],
        LocalShape::Rect { a, b } => {
            let corners = [
                Point::new(a.x, a.y),
                Point::new(b.x, a.y),
                Point::new(b.x, b.y),
                Point::new(a.x, b.y),
            ];
            vec![Shape::Polygon {
                points: corners.into_iter().map(&place).collect(),
                aperture: 0,
            }]
        }
        LocalShape::Polygon { aperture, points } => vec![Shape::Polygon {
            points: points.iter().copied().map(&place).collect(),
            aperture: *aperture,
        }],
        LocalShape::Path { width, points } => {
            if points.len() == 1 {
                return vec![Shape::circle(place(points[0]), *width)];
            }
            points
                .windows(2)
                .map(|w| Shape::Capsule {
                    a: place(w[0]),
                    b: place(w[1]),
                    width: *width,
                })
                .collect()
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Two 0402-style parts on F.Cu joined by net SIG; a through-hole test
    /// point on net GND; a GND plane on In1.Cu.
    pub const SMALL_DSN: &str = r#"(pcb test.dsn
  (parser (string_quote ") (space_in_quoted_tokens on) (host_cad "KiCad's Pcbnew"))
  (resolution um 10)
  (unit um)
  (structure
    (layer F.Cu (type signal))
    (layer In1.Cu (type power))
    (layer B.Cu (type signal))
    (plane GND (polygon In1.Cu 0  0 0  10000 0  10000 -10000  0 -10000))
    (via "Via[0-2]_600:300_um")
  )
  (placement
    (component R0402
      (place R1 1000 -1000 front 0)
      (place R2 5000 -1000 front 90)
    )
    (component TP
      (place TP1 8000 -8000 back 0)
    )
  )
  (library
    (image R0402
      (pin Rect 1 -500 0)
      (pin Rect 2 500 0)
    )
    (image TP
      (pin Round 1 0 0)
    )
    (padstack Rect (shape (rect F.Cu -250 -300 250 300)) (attach off))
    (padstack Round (shape (circle signal 1000)) (attach off))
    (padstack "Via[0-2]_600:300_um"
      (shape (circle F.Cu 600)) (shape (circle In1.Cu 600)) (shape (circle B.Cu 600))
      (attach off))
  )
  (network
    (net SIG (pins R1-2 R2-1))
    (net GND (pins R1-1 TP1-1))
    (net "N C" (pins R2-2))
  )
  (wiring
    (wire (path F.Cu 200  1500 -1000  5000 -1000  5000 -1500)(net SIG)(type normal))
  )
)"#;

    #[test]
    fn parses_small_dsn_exactly() {
        let dsn = parse_dsn(SMALL_DSN).unwrap();
        assert_eq!(dsn.layers, ["F.Cu", "In1.Cu", "B.Cu"]);
        assert_eq!(dsn.placements.len(), 3);
        assert_eq!(dsn.nets["SIG"].len(), 2);
        assert_eq!(dsn.nets["N C"][0].to_string(), "R2-2");
        assert_eq!(dsn.planes[0].net, "GND");
        assert_eq!(dsn.wiring.wires[0].width, 200_000);
        assert_eq!(
            dsn.wiring.wires[0].points[0],
            Point::new(1_500_000, -1_000_000)
        );
        assert!(dsn.unsupported.is_empty());
    }

    #[test]
    fn placement_rotates_and_mirrors() {
        let dsn = parse_dsn(SMALL_DSN).unwrap();
        let r2 = dsn.placements.iter().find(|p| p.reference == "R2").unwrap();
        let pin1 = &dsn.images["R0402"].pins[0];
        // R2 at (5000, -1000) um rotated 90 degrees: pin 1 (-500, 0) -> (0, -500).
        assert_eq!(
            place_point(Point::new(0, 0), pin1, r2),
            Point::new(5_000_000, -1_500_000)
        );
        let tp = dsn
            .placements
            .iter()
            .find(|p| p.reference == "TP1")
            .unwrap();
        assert!(tp.back);
        assert_eq!(mirror_layer("F.Cu", &dsn.layers), "B.Cu");
    }

    #[test]
    fn rejects_inexact_and_unsupported_values() {
        let inexact = SMALL_DSN.replace("1000 -1000 front 0", "1000.0001 -1000 front 0");
        assert!(matches!(parse_dsn(&inexact), Err(RouteError::NotExact(_))));
        let rotated = SMALL_DSN.replace("5000 -1000 front 90", "5000 -1000 front 45");
        assert!(matches!(
            parse_dsn(&rotated),
            Err(RouteError::Unsupported(_))
        ));
    }

    #[test]
    fn parses_ses_in_resolution_steps() {
        let ses = r#"(session test
  (base_design test)
  (routes
    (resolution um 10)
    (parser (host_cad "KiCad's Pcbnew"))
    (library_out
      (padstack "Via[0-2]_600:300_um" (shape (circle F.Cu 6000 0 0)) (shape (circle B.Cu 6000 0 0)) (attach off)))
    (network_out
      (net SIG
        (wire (path F.Cu 2000  15000 -10000  50000 -10000))
        (via "Via[0-2]_600:300_um" 50000 -10000)))))"#;
        let copper = parse_ses(ses).unwrap();
        assert_eq!(copper.wires.len(), 1);
        assert_eq!(copper.wires[0].net, "SIG");
        assert_eq!(copper.wires[0].width, 200_000);
        assert_eq!(copper.wires[0].points[1], Point::new(5_000_000, -1_000_000));
        assert_eq!(copper.vias[0].at, Point::new(5_000_000, -1_000_000));
        assert_eq!(copper.padstacks.len(), 1);
    }

    #[test]
    fn merged_deduplicates_reversed_bent_wires_and_keeps_distinct_ones() {
        let base_wire = Wire {
            net: "A".into(),
            layer: "L".into(),
            width: 100_000,
            route_type: Some("fix".into()),
            points: vec![
                Point::new(0, 0),
                Point::new(500_000, 0),
                Point::new(500_000, 500_000),
            ],
        };
        let base = RoutedCopper {
            wires: vec![base_wire.clone()],
            ..RoutedCopper::default()
        };
        let reversed = RoutedCopper {
            wires: vec![Wire {
                points: base_wire.points.iter().copied().rev().collect(),
                route_type: Some("normal".into()),
                ..base_wire.clone()
            }],
            ..RoutedCopper::default()
        };
        let merged = base.merged(&reversed);
        assert_eq!(merged.wires.len(), 1);

        // Different bend, layer, width, or net stay distinct.
        let distinct = RoutedCopper {
            wires: vec![
                Wire {
                    points: vec![
                        Point::new(0, 0),
                        Point::new(0, 500_000),
                        Point::new(500_000, 500_000),
                    ],
                    ..base_wire.clone()
                },
                Wire {
                    layer: "B.Cu".into(),
                    ..base_wire.clone()
                },
                Wire {
                    width: 120_000,
                    ..base_wire.clone()
                },
                Wire {
                    net: "B".into(),
                    ..base_wire
                },
            ],
            ..RoutedCopper::default()
        };
        assert_eq!(base.merged(&distinct).wires.len(), 5);
    }

    #[test]
    fn connected_two_pin_fixture_keeps_length_and_budget_verdict_with_reversed_copy() {
        use crate::check::{check, LinkStatus};
        use crate::connectivity::analyze;
        use crate::contract::{
            Connectivity, Enforcement, FileIdentity, LengthBudget, LinkObligation, RouteJob,
            RouteResult, JOB_FORMAT,
        };
        use crate::units::Nm;

        // SMALL_DSN already has net SIG connecting R1-2 (1500, -1000) um to R2-1 (5000, -1500) um.
        let text = SMALL_DSN.replace(
            "(wire (path F.Cu 200  1500 -1000  5000 -1000  5000 -1500)(net SIG)(type normal))",
            "(wire (path F.Cu 200  1500 -1000  5000 -1000  5000 -1500)(net SIG)(type fix))",
        );
        let dsn = parse_dsn(&text).unwrap();
        let retained = dsn.wiring.kept_by_router();
        assert_eq!(retained.wires.len(), 1);
        let wire = &retained.wires[0];

        let absent = analyze(&dsn, &retained, "sha").unwrap();
        let forward_ses = RoutedCopper {
            wires: vec![Wire {
                route_type: Some("normal".into()),
                ..wire.clone()
            }],
            ..RoutedCopper::default()
        };
        let reversed_ses = RoutedCopper {
            wires: vec![Wire {
                route_type: Some("normal".into()),
                points: wire.points.iter().copied().rev().collect(),
                ..wire.clone()
            }],
            ..RoutedCopper::default()
        };
        let forward = analyze(&dsn, &retained.merged(&forward_ses), "sha").unwrap();
        let reversed = analyze(&dsn, &retained.merged(&reversed_ses), "sha").unwrap();

        let net_of = |r: &RouteResult| r.nets.iter().find(|n| n.net == "SIG").unwrap().clone();
        let expected_len = Nm(4_000_000);
        for res in [&absent, &forward, &reversed] {
            let sig = net_of(res);
            assert_eq!(sig.connectivity, Connectivity::Connected);
            assert_eq!(sig.routed_length, expected_len);
        }

        let job = RouteJob {
            format: JOB_FORMAT.into(),
            board: FileIdentity {
                path: "small.dsn".into(),
                sha256: "sha".into(),
            },
            links: vec![LinkObligation {
                id: "sig".into(),
                nets: vec!["SIG".into()],
                length_budget: Some(LengthBudget {
                    max: Nm(5_000_000),
                    enforcement: Enforcement::Check,
                }),
                matched_group: None,
                pathway_limits: vec![],
            }],
            matched_groups: vec![],
        };
        for res in [&absent, &forward, &reversed] {
            let verdict = check(&job, res);
            assert_eq!(verdict.links[0].status, LinkStatus::Passed);
            assert!(verdict.all_passed());
        }
    }
}
