//! Wiring rules (RT-ARCH-812 finding 9): the intended port pairing of two tiers, checked against
//! the built connectivity.
//!
//! A rule names two port sets (`RT_WIRING_FROM`, `RT_WIRING_TO`: pins of switch or computer
//! ports) and a pattern: `full_bipartite`, `one_to_one` or `explicit`. Reachability cannot tell a
//! crossed Clos trunk leg from a straight one; this check can, because it compares the far end of
//! each from port with the one the pattern gives.
//!
//! Ports are numbered by the sets themselves, in natural order of their paths (digit runs compare
//! as numbers): a device's ordinal among the distinct devices of its set, and a port's ordinal
//! among that device's ports in the set. The map is integer arithmetic over named indices,
//! parsed and evaluated here; no Tcl runs at check time. The built connections are already end to
//! end between device ports (passive parts such as a trunk assembly or a panel are the path, and
//! their own ports are never compared), so a pattern authored inside a passive shuffle is
//! verified at the switches. One index over the connections and one visit per from port make the
//! check linear in the ports checked.
//!
//! Findings are `wiring_mismatch` (from port, expected port, actual far end) and `wiring_missing`
//! (a from port with no link). They are [`IsolationFinding`]s: `error` rejects the design,
//! `warning` accepts and lists them, and reload recomputes them.
use crate::verilog_hops::{HopConstraints, TerminalBindingEvidence};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::isolation::{IsolationFinding, IsolationFindingKind, IsolationSeverity};
use fabric_model::FabricDef;
use fabric_verilog::{
    constraints::{
        ConstraintDeclaration, ConstraintObligation, ConstraintProperty as P, ConstraintSet,
        ConstraintValue, ObjectKind,
    },
    identity::escape,
};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

mod saved;

pub(crate) use saved::replay as replay_saved;

pub(crate) const HOP_CAPTURE_FACT: &str = "wiring_hop_capture";

/// The accepted root rules, their authored clauses, and the selected device port for each pin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WiringHopCapture {
    pub rules: BTreeMap<String, ConstraintDeclaration>,
    pub clauses: Vec<ConstraintObligation>,
    pub pins: BTreeMap<String, TerminalBindingEvidence>,
}

/// Which evaluator a check runs with. Only tests name `OffByOne`: it makes every mapped index one
/// too large and proves the clean-design and crossed-design tests notice a wrong evaluator.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evaluator {
    Exact,
    OffByOne,
}

/// The outcome of one wiring rule.
#[derive(Debug, Clone)]
pub struct WiringOutcome<'a> {
    pub rule: String,
    pub severity: IsolationSeverity,
    /// How many from ports the rule visited.
    pub ports_checked: usize,
    pub findings: Vec<IsolationFinding>,
    pub clauses: Vec<&'a ConstraintObligation>,
}

// ---------------------------------------------------------------------------------------------
// Expressions

#[derive(Debug, Clone, PartialEq, Eq)]
enum Expr {
    Const(i64),
    Var(usize),
    Neg(Box<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
}

const MAX_EXPR_LEN: usize = 256;
const MAX_EXPR_DEPTH: usize = 32;

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
    names: &'a [&'a str],
    depth: usize,
}

impl Parser<'_> {
    fn skip(&mut self) {
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip();
        self.bytes.get(self.at).copied()
    }

    fn expr(&mut self) -> Result<Expr> {
        let mut left = self.term()?;
        while let Some(op @ (b'+' | b'-')) = self.peek() {
            self.at += 1;
            let right = self.term()?;
            left = Expr::Bin(op as char, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn term(&mut self) -> Result<Expr> {
        let mut left = self.unary()?;
        while let Some(op @ (b'*' | b'/' | b'%')) = self.peek() {
            self.at += 1;
            let right = self.unary()?;
            left = Expr::Bin(op as char, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr> {
        self.depth += 1;
        ensure!(self.depth <= MAX_EXPR_DEPTH, "expression nests too deeply");
        let result = match self.peek() {
            Some(b'-') => {
                self.at += 1;
                Ok(Expr::Neg(Box::new(self.unary()?)))
            }
            Some(b'(') => {
                self.at += 1;
                let inner = self.expr()?;
                ensure!(self.peek() == Some(b')'), "missing closing parenthesis");
                self.at += 1;
                Ok(inner)
            }
            Some(byte) if byte.is_ascii_digit() => {
                let start = self.at;
                while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
                    self.at += 1;
                }
                let value = self.text[start..self.at]
                    .parse::<i64>()
                    .context("integer constant out of range")?;
                Ok(Expr::Const(value))
            }
            Some(byte) if byte.is_ascii_alphabetic() || byte == b'_' => {
                let start = self.at;
                while self
                    .bytes
                    .get(self.at)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                {
                    self.at += 1;
                }
                let name = &self.text[start..self.at];
                match self.names.iter().position(|known| *known == name) {
                    Some(index) => Ok(Expr::Var(index)),
                    None => bail!(
                        "unknown index {name:?} (the indices here are {})",
                        self.names.join(", ")
                    ),
                }
            }
            Some(other) => bail!("unexpected character {:?}", other as char),
            None => bail!("the expression ends early"),
        };
        self.depth -= 1;
        result
    }
}

/// Parse an integer expression over `names`.
fn parse_expr(text: &str, names: &[&str]) -> Result<Expr> {
    ensure!(
        text.len() <= MAX_EXPR_LEN,
        "expression is longer than {MAX_EXPR_LEN} bytes"
    );
    let mut parser = Parser {
        text,
        bytes: text.as_bytes(),
        at: 0,
        names,
        depth: 0,
    };
    let expr = parser.expr()?;
    ensure!(
        parser.peek().is_none(),
        "unexpected {:?} after the expression",
        text[parser.at..].chars().next().unwrap_or(' ')
    );
    Ok(expr)
}

fn eval(expr: &Expr, values: &[i64]) -> Result<i64> {
    Ok(match expr {
        Expr::Const(value) => *value,
        Expr::Var(index) => values[*index],
        Expr::Neg(inner) => eval(inner, values)?
            .checked_neg()
            .context("integer overflow")?,
        Expr::Bin(op, left, right) => {
            let (a, b) = (eval(left, values)?, eval(right, values)?);
            match op {
                '+' => a.checked_add(b),
                '-' => a.checked_sub(b),
                '*' => a.checked_mul(b),
                '/' => {
                    ensure!(b != 0, "division by zero");
                    a.checked_div(b)
                }
                '%' => {
                    ensure!(b != 0, "remainder by zero");
                    a.checked_rem(b)
                }
                _ => unreachable!("the parser emits only + - * / %"),
            }
            .context("integer overflow")?
        }
    })
}

fn eval_with(expr: &Expr, values: &[i64], evaluator: Evaluator) -> Result<i64> {
    let value = eval(expr, values)?;
    match evaluator {
        Evaluator::Exact => Ok(value),
        Evaluator::OffByOne => value.checked_add(1).context("integer overflow"),
    }
}

// ---------------------------------------------------------------------------------------------
// Port sets

/// Natural order: digit runs compare as numbers, everything else byte by byte.
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (x, y) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < x.len() && j < y.len() {
        if x[i].is_ascii_digit() && y[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < x.len() && x[i].is_ascii_digit() {
                i += 1;
            }
            while j < y.len() && y[j].is_ascii_digit() {
                j += 1;
            }
            let (rx, ry) = (
                a[si..i].trim_start_matches('0'),
                b[sj..j].trim_start_matches('0'),
            );
            let order = rx.len().cmp(&ry.len()).then_with(|| rx.cmp(ry));
            if order != Ordering::Equal {
                return order;
            }
        } else {
            let order = x[i].cmp(&y[j]);
            if order != Ordering::Equal {
                return order;
            }
            i += 1;
            j += 1;
        }
    }
    (x.len() - i).cmp(&(y.len() - j)).then_with(|| a.cmp(b))
}

#[derive(Debug, Clone)]
struct Port {
    /// The built model's port path.
    path: String,
    device: String,
}

/// One side of a rule: ports in natural order, grouped by device.
struct PortSet {
    ports: Vec<Port>,
    /// Per device in natural order: the indices into `ports` of its ports, in port order.
    devices: Vec<Vec<usize>>,
    /// Port path to (device ordinal, port ordinal).
    ordinals: BTreeMap<String, (usize, usize)>,
}

impl PortSet {
    fn new(mut ports: Vec<Port>) -> Self {
        ports.sort_by(|a, b| {
            natural_cmp(&a.device, &b.device).then_with(|| natural_cmp(&a.path, &b.path))
        });
        let mut devices: Vec<Vec<usize>> = Vec::new();
        let mut ordinals = BTreeMap::new();
        for (index, port) in ports.iter().enumerate() {
            if index == 0 || ports[index - 1].device != port.device {
                devices.push(Vec::new());
            }
            let device = devices.len() - 1;
            let group = devices.last_mut().expect("a group was just pushed");
            ordinals.insert(port.path.clone(), (device, group.len()));
            group.push(index);
        }
        Self {
            ports,
            devices,
            ordinals,
        }
    }

    /// The index into `ports` of port `port` of device `device`.
    fn index_at(&self, device: i64, port: i64) -> Option<usize> {
        let group = self.devices.get(usize::try_from(device).ok()?)?;
        group.get(usize::try_from(port).ok()?).copied()
    }
}

struct PortResolver<'a> {
    hop: &'a HopConstraints,
    ports: BTreeSet<&'a str>,
}

impl PortResolver<'_> {
    /// The device port a pin selects. A pin of a passive part is refused: wiring rules compare
    /// device ports, joined end to end through whatever passive parts lie between.
    fn port(&self, pin: &str) -> Result<Port> {
        let binding = self.hop.pins.get(pin).with_context(|| {
            format!("pin {pin} has no supported terminal binding; select a pin of a specified part")
        })?;
        let owner = binding.owner.canonical();
        let base = format!("{owner}/{}", escape(&binding.interface));
        let expected = binding
            .hdl_index
            .map_or(base.clone(), |index| format!("{base}[{index}]"));
        ensure!(expected == pin, "pin selector identity mismatch for {pin}");
        let path = format!("{owner}/{}", escape(&binding.terminal));
        ensure!(
            self.ports.contains(path.as_str()),
            "pin {pin} is not a port of a switch or computer ({owner} is a passive part or has no \
             such port): a wiring rule compares device ports end to end, so name the ports of \
             the devices the passive parts join, never the passive parts' own ports"
        );
        Ok(Port {
            path,
            device: owner,
        })
    }
}

fn port_set(
    pins: &[String],
    what: &str,
    resolve: &mut impl FnMut(&str) -> Result<Port>,
) -> Result<PortSet> {
    let mut ports = Vec::with_capacity(pins.len());
    let mut seen = BTreeSet::new();
    for pin in pins {
        let port = resolve(pin).with_context(|| what.to_owned())?;
        ensure!(
            seen.insert(port.path.clone()),
            "{what} names port {} twice (aliased pin selectors)",
            port.path
        );
        ports.push(port);
    }
    ensure!(!ports.is_empty(), "{what} is empty");
    Ok(PortSet::new(ports))
}

// ---------------------------------------------------------------------------------------------
// Rules

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pattern {
    FullBipartite,
    OneToOne,
    Explicit,
}

struct RuleSpec<'a> {
    name: &'a str,
    severity: IsolationSeverity,
    pattern: Pattern,
    from: Vec<String>,
    to: Vec<String>,
    map: Vec<String>,
    pairs: Vec<String>,
    clauses: Vec<&'a ConstraintObligation>,
}

fn read_rules(constraints: &ConstraintSet) -> Result<Vec<RuleSpec<'_>>> {
    let mut rules = Vec::new();
    for name in constraints.wiring_rules.keys() {
        let mut from = None;
        let mut to = None;
        let mut pattern = None;
        let mut map: Option<Vec<String>> = None;
        let mut pairs: Option<Vec<String>> = None;
        let mut severity = IsolationSeverity::Error;
        let mut severity_seen = None;
        let mut clauses = Vec::new();
        for clause in constraints
            .obligations
            .iter()
            .filter(|o| o.kind == ObjectKind::WiringRule && &o.target == name)
        {
            clauses.push(clause);
            let result: Result<()> = (|| {
                let property = clause.property.name();
                match (&clause.property, &clause.value) {
                    (P::WiringFrom, ConstraintValue::PinReferences { pins }) => {
                        from = Some(pins.clone());
                    }
                    (P::WiringTo, ConstraintValue::PinReferences { pins }) => {
                        to = Some(pins.clone());
                    }
                    (P::WiringPattern, ConstraintValue::Text(text)) => {
                        let value = match text.as_str() {
                            "full_bipartite" => Pattern::FullBipartite,
                            "one_to_one" => Pattern::OneToOne,
                            "explicit" => Pattern::Explicit,
                            other => bail!(
                                "{property} {other:?} is not one of full_bipartite, one_to_one, \
                                 explicit"
                            ),
                        };
                        ensure!(
                            pattern.is_none_or(|old| old == value),
                            "conflicting {property} on wiring rule {name}"
                        );
                        pattern = Some(value);
                    }
                    (P::WiringMap, ConstraintValue::Text(text)) => {
                        let values: Vec<String> =
                            text.split(';').map(|part| part.trim().to_owned()).collect();
                        ensure!(
                            map.as_ref().is_none_or(|old| *old == values),
                            "conflicting {property} on wiring rule {name}"
                        );
                        map = Some(values);
                    }
                    (P::WiringPairs, ConstraintValue::Alternatives(values)) => {
                        pairs = Some(values.clone());
                    }
                    (P::WiringSeverity, ConstraintValue::Text(text)) => {
                        let value = match text.as_str() {
                            "error" => IsolationSeverity::Error,
                            "warning" => IsolationSeverity::Warning,
                            other => {
                                bail!("{property} {other:?} must be \"error\" or \"warning\"")
                            }
                        };
                        ensure!(
                            severity_seen.is_none_or(|old| old == value),
                            "conflicting {property} on wiring rule {name}"
                        );
                        severity_seen = Some(value);
                        severity = value;
                    }
                    _ => bail!("invalid typed wiring rule obligation"),
                }
                Ok(())
            })();
            result
                .with_context(|| format!("wiring rule {name}: {}", clause.source_description()))?;
        }
        let missing = |what: &str| format!("wiring rule {name} requires {what}");
        let pattern = pattern.with_context(|| missing("RT_WIRING_PATTERN"))?;
        let from = from.with_context(|| missing("RT_WIRING_FROM"))?;
        let to = to.with_context(|| missing("RT_WIRING_TO"))?;
        match pattern {
            Pattern::Explicit => {
                ensure!(
                    map.is_none(),
                    "wiring rule {name}: RT_WIRING_MAP does not apply to the explicit pattern; \
                     list RT_WIRING_PAIRS"
                );
                ensure!(
                    pairs.is_some(),
                    "wiring rule {name}: the explicit pattern requires RT_WIRING_PAIRS"
                );
            }
            _ => ensure!(
                pairs.is_none(),
                "wiring rule {name}: RT_WIRING_PAIRS applies only to the explicit pattern"
            ),
        }
        rules.push(RuleSpec {
            name,
            severity,
            pattern,
            from,
            to,
            map: map.unwrap_or_default(),
            pairs: pairs.unwrap_or_default(),
            clauses,
        });
    }
    Ok(rules)
}

/// The pairing a rule states: for each from port (by index into the from set), the to port.
fn expected_pairs<'s>(
    rule: &RuleSpec<'_>,
    from: &PortSet,
    to: &'s PortSet,
    resolve: &mut impl FnMut(&str) -> Result<Port>,
    evaluator: Evaluator,
) -> Result<Vec<&'s Port>> {
    let name = rule.name;
    ensure!(
        from.ports.len() == to.ports.len(),
        "wiring rule {name}: RT_WIRING_FROM has {} ports but RT_WIRING_TO has {}; the {} pattern \
         pairs every port, so the sets must be equally large",
        from.ports.len(),
        to.ports.len(),
        match rule.pattern {
            Pattern::FullBipartite => "full_bipartite",
            Pattern::OneToOne => "one_to_one",
            Pattern::Explicit => "explicit",
        }
    );
    let mut expected: Vec<&Port> = Vec::with_capacity(from.ports.len());
    match rule.pattern {
        Pattern::FullBipartite => {
            let (names, default): (&[&str], [&str; 2]) = (&["d", "p", "nd", "np"], ["p", "d"]);
            let sources: Vec<&str> = if rule.map.is_empty() {
                default.to_vec()
            } else {
                rule.map.iter().map(String::as_str).collect()
            };
            ensure!(
                sources.len() == 2,
                "wiring rule {name}: full_bipartite takes two RT_WIRING_MAP expressions \
                 (to-device ordinal, to-port ordinal), got {}",
                sources.len()
            );
            let exprs: Vec<Expr> = sources
                .iter()
                .map(|text| {
                    parse_expr(text, names)
                        .with_context(|| format!("wiring rule {name}: RT_WIRING_MAP {text:?}"))
                })
                .collect::<Result<_>>()?;
            let width = from.devices[0].len();
            ensure!(
                from.devices.iter().all(|group| group.len() == width),
                "wiring rule {name}: full_bipartite needs every RT_WIRING_FROM device to have the \
                 same number of ports"
            );
            let mut hit = vec![false; to.ports.len()];
            let mut reached: Vec<BTreeSet<i64>> = vec![BTreeSet::new(); from.devices.len()];
            for port in &from.ports {
                let (d, p) = from.ordinals[&port.path];
                let values = [
                    i64::try_from(d)?,
                    i64::try_from(p)?,
                    i64::try_from(from.devices.len())?,
                    i64::try_from(width)?,
                ];
                let td = eval_with(&exprs[0], &values, evaluator).with_context(|| {
                    format!("wiring rule {name}: RT_WIRING_MAP for {}", port.path)
                })?;
                let tp = eval_with(&exprs[1], &values, evaluator).with_context(|| {
                    format!("wiring rule {name}: RT_WIRING_MAP for {}", port.path)
                })?;
                let slot = to.index_at(td, tp).with_context(|| {
                    format!(
                        "wiring rule {name}: RT_WIRING_MAP sends from port {} (d={d}, p={p}) to \
                         to-device {td}, port {tp}, which RT_WIRING_TO does not have ({} devices)",
                        port.path,
                        to.devices.len()
                    )
                })?;
                let target = &to.ports[slot];
                ensure!(
                    !hit[slot],
                    "wiring rule {name}: RT_WIRING_MAP is not a bijection: two from ports map to \
                     {} (second is {})",
                    target.path,
                    port.path
                );
                hit[slot] = true;
                ensure!(
                    reached[d].insert(td),
                    "wiring rule {name}: full_bipartite: from device {} reaches to-device {td} \
                     twice",
                    port.device
                );
                expected.push(target);
            }
            for (d, set) in reached.iter().enumerate() {
                ensure!(
                    set.len() == to.devices.len(),
                    "wiring rule {name}: full_bipartite: from device {} reaches {} of the {} \
                     RT_WIRING_TO devices",
                    from.ports[from.devices[d][0]].device,
                    set.len(),
                    to.devices.len()
                );
            }
        }
        Pattern::OneToOne => {
            ensure!(
                rule.map.len() <= 1,
                "wiring rule {name}: one_to_one takes one RT_WIRING_MAP expression (the flat \
                 to-port ordinal), got {}",
                rule.map.len()
            );
            let source = rule.map.first().map_or("i", String::as_str);
            let expr = parse_expr(source, &["i", "n"])
                .with_context(|| format!("wiring rule {name}: RT_WIRING_MAP {source:?}"))?;
            let n = i64::try_from(from.ports.len())?;
            let mut hit = vec![false; to.ports.len()];
            for (i, port) in from.ports.iter().enumerate() {
                let j =
                    eval_with(&expr, &[i64::try_from(i)?, n], evaluator).with_context(|| {
                        format!("wiring rule {name}: RT_WIRING_MAP for {}", port.path)
                    })?;
                let slot = usize::try_from(j)
                    .ok()
                    .filter(|slot| *slot < to.ports.len());
                let slot = slot.with_context(|| {
                    format!(
                        "wiring rule {name}: RT_WIRING_MAP sends from port {} (i={i}) to {j}, \
                         outside the {} RT_WIRING_TO ports",
                        port.path,
                        to.ports.len()
                    )
                })?;
                ensure!(
                    !hit[slot],
                    "wiring rule {name}: RT_WIRING_MAP is not a permutation: two from ports map \
                     to {} (second is {})",
                    to.ports[slot].path,
                    port.path
                );
                hit[slot] = true;
                expected.push(&to.ports[slot]);
            }
        }
        Pattern::Explicit => {
            ensure!(
                rule.pairs.len() % 2 == 0,
                "wiring rule {name}: RT_WIRING_PAIRS must alternate from and to pins"
            );
            let mut target_of = BTreeMap::<String, usize>::new();
            let mut used = BTreeSet::new();
            for pair in rule.pairs.chunks(2) {
                let a = resolve(&pair[0])
                    .with_context(|| format!("wiring rule {name}: RT_WIRING_PAIRS"))?;
                let b = resolve(&pair[1])
                    .with_context(|| format!("wiring rule {name}: RT_WIRING_PAIRS"))?;
                ensure!(
                    from.ordinals.contains_key(&a.path),
                    "wiring rule {name}: RT_WIRING_PAIRS from port {} is not in RT_WIRING_FROM",
                    a.path
                );
                let slot = to
                    .ports
                    .iter()
                    .position(|port| port.path == b.path)
                    .with_context(|| {
                        format!(
                            "wiring rule {name}: RT_WIRING_PAIRS to port {} is not in RT_WIRING_TO",
                            b.path
                        )
                    })?;
                ensure!(
                    target_of.insert(a.path.clone(), slot).is_none(),
                    "wiring rule {name}: RT_WIRING_PAIRS lists from port {} twice",
                    a.path
                );
                ensure!(
                    used.insert(slot),
                    "wiring rule {name}: RT_WIRING_PAIRS lists to port {} twice",
                    b.path
                );
            }
            for port in &from.ports {
                let slot = target_of.get(&port.path).with_context(|| {
                    format!(
                        "wiring rule {name}: RT_WIRING_FROM port {} has no pair in RT_WIRING_PAIRS",
                        port.path
                    )
                })?;
                expected.push(&to.ports[*slot]);
            }
        }
    }
    Ok(expected)
}

/// Judge every wiring rule against the built connections. `evaluator` is `Exact` in production.
#[doc(hidden)]
pub fn judge_rules<'a>(
    components: &crate::verilog::BoundComponents,
    constraints: &'a ConstraintSet,
    fabric: &FabricDef,
    hop: &HopConstraints,
    evaluator: Evaluator,
) -> Result<Vec<WiringOutcome<'a>>> {
    let _ = components;
    if constraints.wiring_rules.is_empty() {
        return Ok(Vec::new());
    }
    let device_ports: BTreeSet<&str> = fabric
        .switches
        .iter()
        .chain(fabric.groups.iter().flat_map(|g| &g.switches))
        .flat_map(|device| device.ports.iter().map(|port| port.path.as_str()))
        .chain(
            fabric
                .computes
                .iter()
                .chain(fabric.groups.iter().flat_map(|g| &g.computes))
                .flat_map(|device| device.ports.iter().map(|port| port.path.as_str())),
        )
        .collect();
    let resolver = PortResolver {
        hop,
        ports: device_ports,
    };
    // The far ends of every port, once: the walk through passive parts is already done, so a
    // connection is an end-to-end pair of device ports.
    let mut far = BTreeMap::<&str, BTreeSet<&str>>::new();
    for link in &fabric.connections {
        far.entry(&link.src_path)
            .or_default()
            .insert(&link.dst_path);
        far.entry(&link.dst_path)
            .or_default()
            .insert(&link.src_path);
    }
    judge(
        constraints,
        |pin| resolver.port(pin),
        |port| {
            Ok(far
                .get(port.path.as_str())
                .into_iter()
                .flatten()
                .map(|end| (*end).to_owned())
                .collect())
        },
        evaluator,
    )
}

/// Judge root wiring rules using the authored pin references and the term route at each source.
/// The walk touches the selected lanes and preserves cable and panel position maps.
pub(crate) fn judge_term_rules(
    cx: &crate::build::BuildCx<'_>,
    evaluated: &fabric_verilog::constraints::Evaluated,
    capture: bool,
) -> Result<(Vec<IsolationFinding>, Option<WiringHopCapture>)> {
    use crate::build::constraints::Whole;
    use crate::build::domains::{named_capture::pin_binding, terminal_of};
    use crate::build::flat_order::FlatVertexKey;
    use crate::build::wiring::{lane_path, render_terminal, terms_along, Locator};

    let constraints = root_wiring_constraints(cx, evaluated)?;
    constraints.validate_source_origins()?;
    let root = cx.ids().root();
    let locator = Locator::new(cx);
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let mut pins = capture.then(BTreeMap::new);
    let outcomes = judge(
        &constraints,
        |pin| {
            let (path, device) = if let Some(pins) = &mut pins {
                if !pins.contains_key(pin) {
                    pins.insert(pin.to_owned(), pin_binding(cx, root, pin)?);
                }
                let binding = &pins[pin];
                let owner = binding.owner.canonical();
                (format!("{owner}/{}", escape(&binding.terminal)), owner)
            } else {
                terminal_of(cx, root, pin)?
            };
            let part = locator.locate(&device)?;
            let terms = terms_along(cx, root, &part);
            let term = *terms.last().expect("a selected port belongs to a term");
            let (_, terminal) = path
                .rsplit_once('/')
                .expect("a port path contains a device");
            ensure!(
                order.device(term).is_some_and(|device| device.slots.get(terminal).is_some_and(|&slot| slot < device.ports)),
                "pin {pin} is not a port of a switch or computer ({device} is a passive part or has no such port): a wiring rule compares device ports end to end, so name the ports of the devices the passive parts join, never the passive parts' own ports"
            );
            Ok(Port { path, device })
        },
        |port| {
            let chain = locator.locate(&port.device)?;
            let (_, terminal) = port
                .path
                .rsplit_once('/')
                .expect("a port path contains a device");
            let start = locator.terminal(&chain, terminal)?;
            Ok(lane_path(cx, &start)?
                .map(|path| render_terminal(cx, root, &path.end))
                .transpose()?
                .into_iter()
                .collect())
        },
        Evaluator::Exact,
    )?;
    let findings = accept_rules(outcomes, &constraints)?;
    let Some(pins) = pins else {
        return Ok((findings, None));
    };
    let clauses = recorded_clauses(&constraints)?;
    Ok((
        findings,
        Some(WiringHopCapture {
            rules: constraints.wiring_rules,
            clauses,
            pins,
        }),
    ))
}

fn recorded_clauses(constraints: &ConstraintSet) -> Result<Vec<ConstraintObligation>> {
    // Root set queries are appended during term evaluation. Restore the flat clause order and
    // its textual order within membership sets. Explicit pairs already carry their authored order.
    let clauses = constraints
        .obligations
        .iter()
        .filter(|clause| clause.kind == ObjectKind::WiringRule)
        .cloned()
        .map(|mut clause| {
            if let ConstraintValue::PinReferences { pins } = &mut clause.value {
                pins.sort();
            }
            clause
        });
    crate::constraint_blocks::merge_placed_obligations(constraints, vec![], clauses)
}

/// A root pin query can be stored as a scoped set. Resolve those value sets alongside the
/// rule's literal pin references and retain each property's source.
fn root_wiring_constraints(
    cx: &crate::build::BuildCx<'_>,
    evaluated: &fabric_verilog::constraints::Evaluated,
) -> Result<ConstraintSet> {
    use crate::build::constraints::Whole;
    use crate::build::scoped::ScopedSets;

    let mut root = evaluated.root.clone();
    let sets = cx.get::<ScopedSets>(Whole)?;
    for (index, scoped) in evaluated.scoped.iter().enumerate() {
        let clause = &scoped.obligation;
        if scoped.term != cx.ids().root().0
            || clause.kind != ObjectKind::WiringRule
            || !matches!(clause.property, P::WiringFrom | P::WiringTo)
        {
            continue;
        }
        let mut obligation = clause.as_obligation()?;
        let ConstraintValue::PinReferences { pins } = &obligation.value else {
            bail!("{} requires pins", obligation.property.name());
        };
        let what = format!("{} on {}", obligation.property.name(), obligation.target);
        let pins = crate::build::domains::set_pins(cx, &sets, index, pins, &what)?;
        obligation.value = ConstraintValue::PinReferences { pins };
        root.obligations.push(obligation);
    }
    Ok(root)
}

/// Preserve the flat diagnostic and source obligations for an error rule, and retain warnings
/// for producer disclosures.
pub(crate) fn accept_rules(
    outcomes: Vec<WiringOutcome<'_>>,
    constraints: &ConstraintSet,
) -> Result<Vec<IsolationFinding>> {
    let mut accepted = Vec::new();
    for outcome in outcomes {
        if outcome.findings.is_empty() {
            continue;
        }
        match outcome.severity {
            IsolationSeverity::Warning => accepted.extend(outcome.findings),
            IsolationSeverity::Error => {
                let shown: Vec<_> = outcome
                    .findings
                    .iter()
                    .take(8)
                    .map(|f| f.message.as_str())
                    .collect();
                let more = outcome.findings.len() - shown.len();
                let mut message = format!("wiring rule {}: {}", outcome.rule, shown.join("; "));
                if more > 0 {
                    message.push_str(&format!("; and {more} more"));
                }
                return Err(
                    crate::verilog_constraints::ConstraintRejection::new(message)
                        .with_obligations(outcome.clauses.iter().copied(), constraints)
                        .into(),
                );
            }
        }
    }
    Ok(accepted)
}

fn judge<'a>(
    constraints: &'a ConstraintSet,
    mut resolve: impl FnMut(&str) -> Result<Port>,
    far: impl Fn(&Port) -> Result<Vec<String>>,
    evaluator: Evaluator,
) -> Result<Vec<WiringOutcome<'a>>> {
    let rules = read_rules(constraints)?;
    let mut outcomes = Vec::new();
    for rule in &rules {
        let from = port_set(
            &rule.from,
            &format!("wiring rule {}: RT_WIRING_FROM", rule.name),
            &mut resolve,
        )?;
        let to = port_set(
            &rule.to,
            &format!("wiring rule {}: RT_WIRING_TO", rule.name),
            &mut resolve,
        )?;
        let expected = expected_pairs(rule, &from, &to, &mut resolve, evaluator)?;
        let mut findings = Vec::new();
        for (port, wanted) in from.ports.iter().zip(expected) {
            let (d, p) = from.ordinals[&port.path];
            let actual = far(port)?;
            let finding = match actual.as_slice() {
                [] => {
                    let mut finding = IsolationFinding::new(
                        rule.name,
                        rule.severity,
                        IsolationFindingKind::WiringMissing,
                        Vec::new(),
                        format!(
                            "{}: from port {} (device {d}, port {p}) should reach {} but has no \
                             link",
                            IsolationFindingKind::WiringMissing.as_str(),
                            port.path,
                            wanted.path
                        ),
                    );
                    finding.from_port = Some(port.path.clone());
                    finding.expected_port = Some(wanted.path.clone());
                    finding
                }
                [end] if end == &wanted.path => continue,
                ends => {
                    let actual = ends.join(", ");
                    let mut finding = IsolationFinding::new(
                        rule.name,
                        rule.severity,
                        IsolationFindingKind::WiringMismatch,
                        Vec::new(),
                        format!(
                            "{}: from port {} (device {d}, port {p}) should reach {} but is \
                             wired to {actual}",
                            IsolationFindingKind::WiringMismatch.as_str(),
                            port.path,
                            wanted.path
                        ),
                    );
                    finding.from_port = Some(port.path.clone());
                    finding.expected_port = Some(wanted.path.clone());
                    finding.actual_port = Some(actual);
                    finding
                }
            };
            findings.push(finding);
        }
        outcomes.push(WiringOutcome {
            rule: rule.name.to_owned(),
            severity: rule.severity,
            ports_checked: from.ports.len(),
            findings,
            clauses: rule.clauses.clone(),
        });
    }
    Ok(outcomes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(text: &str, names: &[&str], values: &[i64]) -> i64 {
        eval(&parse_expr(text, names).unwrap(), values).unwrap()
    }

    #[test]
    fn arithmetic_is_integer_with_c_precedence_and_truncation() {
        let names = ["d", "p"];
        assert_eq!(value("1 + 2 * 3", &names, &[0, 0]), 7);
        assert_eq!(value("(1 + 2) * 3", &names, &[0, 0]), 9);
        assert_eq!(value("7 / 2", &names, &[0, 0]), 3);
        assert_eq!(value("-7 / 2", &names, &[0, 0]), -3);
        assert_eq!(value("-7 % 3", &names, &[0, 0]), -1);
        assert_eq!(value("10 - 3 - 2", &names, &[0, 0]), 5);
        assert_eq!(value("8 * d + p", &names, &[3, 5]), 29);
        assert_eq!(value("- -d", &names, &[4, 0]), 4);
        assert_eq!(value("(p + 1) % 8", &names, &[0, 7]), 0);
    }

    #[test]
    fn malformed_expressions_are_refused_with_reasons() {
        let names = ["d"];
        let reason = |text: &str| format!("{:#}", parse_expr(text, &names).unwrap_err());
        assert!(reason("q + 1").contains("unknown index \"q\""));
        assert!(reason("d +").contains("ends early"));
        assert!(reason("(d").contains("closing parenthesis"));
        assert!(reason("d d").contains("after the expression"));
        assert!(reason("d $ 1").contains("after the expression"));
        assert!(reason("1.5").contains("after the expression"));
        let divide = parse_expr("1 / (d - d)", &names).unwrap();
        assert!(eval(&divide, &[2])
            .unwrap_err()
            .to_string()
            .contains("zero"));
        let big = parse_expr("9223372036854775807 + d", &names).unwrap();
        assert!(eval(&big, &[1])
            .unwrap_err()
            .to_string()
            .contains("overflow"));
    }

    #[test]
    fn natural_order_compares_digit_runs_as_numbers() {
        let mut paths = vec!["a/p10", "a/p2", "a/p1", "a[10]/p0", "a[2]/p0"];
        paths.sort_by(|x, y| natural_cmp(x, y));
        assert_eq!(paths, ["a/p1", "a/p2", "a/p10", "a[2]/p0", "a[10]/p0"]);
    }
}
