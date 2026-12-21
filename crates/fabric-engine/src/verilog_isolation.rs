//! Plane contracts (RT-ARCH-742, slice A): named planes are sets of failure elements, and a
//! contract over several planes requires chosen element kinds to be disjoint between them.
//!
//! A plane is either listed (`RT_PLANE_ELEMENTS`: switches, crossbars, cables, assemblies, lanes
//! and racks) or derived from a network domain (`RT_PLANE_FROM_DOMAIN`). The closure rule: a
//! plane that claims a link (a cable, an assembly or a lane) also claims the switch at each
//! non-endpoint end of it, so a link that lands on another plane's switch makes that switch
//! shared without any further authoring. Endpoints (computers) are never plane elements.
//!
//! Findings are exact facts: `shared_element` (an element of a disjoint kind in two planes),
//! `crossing_link` (a link claimed by one plane that lands on a switch native to another),
//! `pair_below_min` (a pair of endpoints connected in fewer than `RT_CONTRACT_MIN_PLANES` planes)
//! and `single_failure` (one element whose loss costs a pair more planes than
//! `RT_CONTRACT_MAX_PLANES_LOST`, or leaves it below the minimum). Slice B (4.2 and 4.3 of the
//! design) runs in [`crate::verilog_plane_resilience`].
use crate::build::{
    flat_order::{DeviceInfo, Seq},
    routes::{ModelSource, PanelWires},
    wiring::{closed_lanes::ClosedLanes, LanePath, Pinned},
};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::cable_assembly::{AssemblyTerminalRole, AssemblyTermination, CableAssemblyDef};
use fabric_model::isolation::IsolationSeverity;
use fabric_model::normalized::Model;
use fabric_model::{ConnectionDef, FabricDef};
use fabric_verilog::{
    constraints::{
        ConstraintObligation, ConstraintProperty as P, ConstraintSet, ConstraintValue, ObjectKind,
    },
    specification::ComponentKind,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod closed_owner;
mod domain_seeds;
mod endpoints;
mod inherited_wires;
mod open_owner;
pub(crate) mod plane_members;
mod saved_switches;
mod threshold_findings;

use closed_owner::RoutePhase;
use threshold_findings::{BelowMinimum, Failure, FailureOrder, ThresholdFindings};

/// Accepted contract findings. Persisted under `isolation_encoding`
/// (ISOLATION_FINDINGS_ENCODING) and required to equal the recomputation from the captured
/// constraints and model on reload.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsolationConstraints {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<IsolationFinding>,
    /// The verdict facts of each declared contract, for the graph checks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contracts: Vec<ContractRecord>,
}

pub use fabric_model::isolation::{
    ContractRecord, ElementCut, IsolationFinding, IsolationFindingKind, ISOLATION_FINDINGS_ENCODING,
};

/// The declared contract names, sorted and unique.
pub fn declared_contracts(constraints: &ConstraintSet) -> Vec<String> {
    constraints.contracts.keys().cloned().collect()
}

/// The network domains the derived planes of each contract that judges disjointness cover; a
/// short between declared reachability domains within one such set is accepted by its contract
/// (RT-ARCH-812).
pub fn contract_domains(
    constraints: &ConstraintSet,
) -> Vec<fabric_model::disclosures::ContractDomains> {
    let mut plane_domain = BTreeMap::new();
    let mut contract_planes = BTreeMap::new();
    let mut judges = BTreeSet::new();
    for o in &constraints.obligations {
        match (&o.property, &o.value) {
            (P::PlaneFromDomain, ConstraintValue::Text(domain)) => {
                plane_domain.insert(o.target.as_str(), domain.as_str());
            }
            (P::ContractPlanes, ConstraintValue::Alternatives(planes)) => {
                contract_planes.insert(o.target.as_str(), planes);
            }
            (P::ContractDisjoint, ConstraintValue::Alternatives(kinds)) if !kinds.is_empty() => {
                judges.insert(o.target.as_str());
            }
            _ => {}
        }
    }
    contract_planes
        .into_iter()
        .filter(|(contract, _)| judges.contains(contract))
        .map(
            |(contract, planes)| fabric_model::disclosures::ContractDomains {
                contract: contract.to_owned(),
                domains: planes
                    .iter()
                    .filter_map(|plane| {
                        plane_domain.get(plane.as_str()).map(|d| {
                            let key = crate::verilog_hops::named_domain_key(d);
                            key.strip_prefix("domain:").unwrap_or(&key).to_owned()
                        })
                    })
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
            },
        )
        .filter(|entry| !entry.domains.is_empty())
        .collect()
}

/// The kinds of failure element a plane can own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Kind {
    Switch,
    Crossbar,
    Cable,
    Assembly,
    Lane,
    Rack,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Switch => "switch",
            Self::Crossbar => "crossbar",
            Self::Cable => "cable",
            Self::Assembly => "assembly",
            Self::Lane => "lane",
            Self::Rack => "rack",
        }
    }
    fn parse(name: &str, property: &str) -> Result<Self> {
        Ok(match name {
            "switch" => Self::Switch,
            "crossbar" => Self::Crossbar,
            "cable" => Self::Cable,
            "assembly" => Self::Assembly,
            "lane" => Self::Lane,
            "rack" => Self::Rack,
            other => bail!(
                "{property} element kind {other:?} is not one of switch, crossbar, cable, \
                 assembly, lane, rack"
            ),
        })
    }
}

/// One failure element: its kind and its identity (a cell path for switches, crossbars, cables,
/// assemblies and racks; the lane port path for a lane).
type Element = (Kind, String);

/// Whether a contract's disjointness covers an element of this kind. A `cable` clause covers
/// assemblies too: an assembly is a multi-leg cable.
fn judged(disjoint: &BTreeSet<Kind>, kind: Kind) -> bool {
    disjoint.contains(&kind) || (kind == Kind::Assembly && disjoint.contains(&Kind::Cable))
}

/// What a plane owns: elements and the links (connection indices) its cables, assemblies and
/// lanes carry.
#[derive(Debug, Clone, Default)]
struct Members {
    elements: BTreeSet<Element>,
    links: BTreeSet<usize>,
}

/// Which side of the closure rule a check runs on. Only tests name `Skip`: it removes the
/// closure and proves the crossed-trunk regression then passes wrongly.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClosureRule {
    Claim,
    Skip,
}

thread_local! {
    static PLACED_ROUTE_ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Connection rows materialized by the calling thread's isolation route builder.
#[doc(hidden)]
pub fn isolation_placed_route_rows() -> usize {
    PLACED_ROUTE_ROWS.with(std::cell::Cell::get)
}

/// Closed-owner topology attempts after proving containment and parent wiring.
#[doc(hidden)]
pub fn isolation_closed_owner_attempts() -> usize {
    closed_owner::attempts()
}

thread_local! {
    static TOPOLOGY_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static DOMAIN_SEED_PREFLIGHTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static DOMAIN_SEED_BOXES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static RECIPROCAL_LANES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PROVED_PANEL_STARTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PLANE_DERIVATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static ROUTE_RETRACES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Number of individual member-name walks before the real route closure.
#[doc(hidden)]
pub fn isolation_domain_seed_preflights() -> usize {
    DOMAIN_SEED_PREFLIGHTS.with(std::cell::Cell::get)
}

/// Relative member boxes resolved by the typed isolation startup.
#[doc(hidden)]
pub fn isolation_domain_seed_boxes() -> usize {
    DOMAIN_SEED_BOXES.with(std::cell::Cell::get)
}

/// Reverse closure starts certified by a complete rooted forward walk.
#[doc(hidden)]
pub fn isolation_reciprocal_lanes() -> usize {
    RECIPROCAL_LANES.with(std::cell::Cell::get)
}

/// Pending starts on a panel already traversed by a proved reciprocal lane.
#[doc(hidden)]
pub fn isolation_proved_panel_starts() -> usize {
    PROVED_PANEL_STARTS.with(std::cell::Cell::get)
}

/// Proposed joins, consumed joins and ranged panel starts.
#[doc(hidden)]
pub fn isolation_joined_lane_counts() -> [usize; 3] {
    crate::build::wiring::closed_lanes::joined_counts()
}

/// Root net requests and constructed typed interval sections in the derived route reader.
#[doc(hidden)]
pub fn isolation_net_section_counts() -> [usize; 2] {
    crate::build::wiring::closed_lanes::net_section_counts()
}

/// Placed lane spans and answers obtained from them in the reciprocal queue.
#[doc(hidden)]
pub fn isolation_placed_range_counts() -> [usize; 2] {
    crate::build::wiring::closed_lanes::placed_range_counts()
}

/// First corridor requests supplied by the checked outer attachment and local tails.
#[doc(hidden)]
pub fn isolation_outer_route_count() -> usize {
    crate::build::wiring::closed_lanes::outer_route_count()
}

/// Independently root every projected lane while checking the normal closure.
#[doc(hidden)]
pub fn check_isolation_placed_ranges<T>(run: impl FnOnce() -> T) -> T {
    crate::build::wiring::closed_lanes::check_placed_ranges(run)
}

/// Route streams whose existing typed walks prove the final composition.
#[doc(hidden)]
pub fn isolation_witnessed_compositions() -> usize {
    crate::build::routes::witnessed_route_compositions()
}

/// Previously walked terminal starts replayed by the placed isolation route builder.
#[doc(hidden)]
pub fn isolation_route_retraces() -> usize {
    ROUTE_RETRACES.with(std::cell::Cell::get)
}

/// Complete root walks, proven relative-path reads and distinct proven templates on this thread.
#[doc(hidden)]
pub fn isolation_lane_walk_counts() -> [usize; 3] {
    crate::build::wiring::closed_lanes::walk_counts()
}

/// Indexes built and planes derived from a domain by the calling thread. A validation builds one
/// index however many planes and contracts it judges, so builds stay at or below derivations
/// whenever planes are derived (RT-ARCH-760); callers read the difference of two readings.
pub fn isolation_reach_counts() -> (usize, usize) {
    (
        TOPOLOGY_BUILDS.with(|count| count.get()),
        PLANE_DERIVATIONS.with(|count| count.get()),
    )
}

enum ComponentKinds<'a> {
    Flat(&'a crate::verilog::BoundComponents),
    Placed(&'a BTreeMap<String, ComponentKind>),
}

impl ComponentKinds<'_> {
    fn kind(&self, path: &str) -> Option<ComponentKind> {
        match self {
            Self::Flat(components) => components.get(path).map(|part| part.specification.kind),
            Self::Placed(components) => components.get(path).copied(),
        }
    }
}

/// The model's switches, endpoints, links and assemblies, indexed once per validation.
struct Topology<'a> {
    connections: &'a [ConnectionDef],
    domains: &'a BTreeMap<String, Vec<String>>,
    components: Option<ComponentKinds<'a>>,
    /// Port path to the switch that owns it.
    switch_ports: BTreeMap<String, String>,
    /// Port path to the computer that owns it.
    compute_ports: BTreeMap<String, String>,
    explicit_endpoints: BTreeSet<String>,
    links_of_segment: BTreeMap<&'a str, Vec<usize>>,
    links_at_port: BTreeMap<&'a str, Vec<usize>>,
    assemblies: BTreeMap<&'a str, &'a CableAssemblyDef>,
    /// Per assembly, its lanes in order: the lane port path and the link that lane carries.
    lanes: BTreeMap<&'a str, Vec<(String, Option<usize>)>>,
    /// Lane port path to its assembly.
    lane_assembly: BTreeMap<String, &'a str>,
}

impl<'a> Topology<'a> {
    fn new(components: &'a crate::verilog::BoundComponents, fabric: &'a FabricDef) -> Self {
        TOPOLOGY_BUILDS.with(|count| count.set(count.get() + 1));
        let mut switch_ports = BTreeMap::new();
        for switch in fabric
            .switches
            .iter()
            .chain(fabric.groups.iter().flat_map(|g| &g.switches))
        {
            for port in &switch.ports {
                switch_ports.insert(port.path.clone(), switch.path.clone());
            }
        }
        let mut compute_ports = BTreeMap::new();
        for compute in fabric
            .computes
            .iter()
            .chain(fabric.groups.iter().flat_map(|g| &g.computes))
        {
            for port in &compute.ports {
                compute_ports.insert(port.path.clone(), compute.path.clone());
            }
        }
        Self::from_routes(
            &fabric.connections,
            &fabric.required_reachability_domains,
            Some(ComponentKinds::Flat(components)),
            switch_ports,
            compute_ports,
            BTreeSet::new(),
            &fabric.cable_assemblies,
        )
    }

    fn from_routes(
        connections: &'a [ConnectionDef],
        domains: &'a BTreeMap<String, Vec<String>>,
        components: Option<ComponentKinds<'a>>,
        switch_ports: BTreeMap<String, String>,
        compute_ports: BTreeMap<String, String>,
        explicit_endpoints: BTreeSet<String>,
        cable_assemblies: &'a [CableAssemblyDef],
    ) -> Self {
        let mut links_of_segment = BTreeMap::<&str, Vec<usize>>::new();
        let mut links_at_port = BTreeMap::<&str, Vec<usize>>::new();
        for (index, link) in connections.iter().enumerate() {
            for segment in &link.segment_cable_ids {
                links_of_segment.entry(segment).or_default().push(index);
            }
            links_at_port.entry(&link.src_path).or_default().push(index);
            links_at_port.entry(&link.dst_path).or_default().push(index);
        }
        let assemblies: BTreeMap<&str, &CableAssemblyDef> = cable_assemblies
            .iter()
            .map(|assembly| (assembly.id.as_str(), assembly))
            .collect();
        let mut lanes = BTreeMap::new();
        let mut lane_assembly = BTreeMap::new();
        for (id, assembly) in &assemblies {
            // The lanes of an assembly are the lane ports of its common terminal (the first
            // terminal when it has none), in order: the same lanes `lane_port_paths` reports.
            let terminal = assembly
                .terminals
                .iter()
                .find(|t| t.role == AssemblyTerminalRole::Common)
                .or_else(|| assembly.terminals.first());
            let ports = match terminal.map(|t| &t.termination) {
                Some(AssemblyTermination::Mated { lane_ports, .. }) => lane_ports.clone(),
                _ => Vec::new(),
            };
            let carrying = links_of_segment.get(id).map(Vec::as_slice).unwrap_or(&[]);
            let entries = ports
                .into_iter()
                .map(|port| {
                    let link = carrying.iter().copied().find(|index| {
                        let link = &connections[*index];
                        link.src_path == port || link.dst_path == port
                    });
                    lane_assembly.insert(port.clone(), *id);
                    (port, link)
                })
                .collect();
            lanes.insert(*id, entries);
        }
        Self {
            connections,
            domains,
            components,
            switch_ports,
            compute_ports,
            explicit_endpoints,
            links_of_segment,
            links_at_port,
            assemblies,
            lanes,
            lane_assembly,
        }
    }

    /// The switches at the non-endpoint ends of a link.
    fn switch_ends(&self, link: usize) -> Vec<&str> {
        let link = &self.connections[link];
        [&link.src_path, &link.dst_path]
            .into_iter()
            .filter_map(|port| self.switch_ports.get(port).map(String::as_str))
            .collect()
    }

    fn link_name(&self, link: usize) -> String {
        let link = &self.connections[link];
        format!("{} - {}", link.src_path, link.dst_path)
    }

    /// The endpoints (computers) a link ends on.
    fn endpoints(&self, link: usize) -> BTreeSet<&str> {
        let link = &self.connections[link];
        [&link.src_path, &link.dst_path]
            .into_iter()
            .filter_map(|port| self.compute_ports.get(port).map(String::as_str))
            .collect()
    }

    /// A cable, assembly or lane every link of which ends on the one same endpoint: its loss
    /// separates only pairs that contain that endpoint.
    fn endpoint_local(&self, element: &Element) -> bool {
        let links: Vec<usize> = match element.0 {
            Kind::Cable | Kind::Assembly => self
                .links_of_segment
                .get(element.1.as_str())
                .cloned()
                .unwrap_or_default(),
            _ => return false,
        };
        let mut owners = BTreeSet::new();
        for link in links {
            let ends = self.endpoints(link);
            if ends.len() != 1 {
                return false;
            }
            owners.extend(ends);
        }
        owners.len() == 1
    }

    /// Claim an assembly: itself, its links and its lanes.
    fn claim_assembly(&self, id: &str, into: &mut Members) {
        into.elements.insert((Kind::Assembly, id.to_owned()));
        if let Some(links) = self.links_of_segment.get(id) {
            into.links.extend(links);
        }
        for (port, _) in self.lanes.get(id).into_iter().flatten() {
            into.elements.insert((Kind::Lane, port.clone()));
        }
    }

    /// Claim a switch and its crossbar.
    fn claim_switch(path: &str, into: &mut Members) {
        into.elements.insert((Kind::Switch, path.to_owned()));
        into.elements.insert((Kind::Crossbar, path.to_owned()));
    }

    /// Resolve one authored `kind:path` element reference against the model.
    fn resolve(&self, typed: &str, into: &mut Members) -> Result<()> {
        let (kind, path) = typed
            .split_once(':')
            .with_context(|| format!("malformed element reference {typed:?}"))?;
        match kind {
            "cell" => match plane_cell(
                path,
                self.components
                    .as_ref()
                    .and_then(|components| components.kind(path)),
            )? {
                PlaneCell::Switch => Self::claim_switch(path, into),
                PlaneCell::Rack => {
                    into.elements.insert((Kind::Rack, path.to_owned()));
                }
                PlaneCell::Cable => {
                    let links = self.links_of_segment.get(path).with_context(|| {
                        format!("cable {path} carries no link in the built model")
                    })?;
                    if self.assemblies.contains_key(path) {
                        self.claim_assembly(path, into);
                    } else {
                        into.elements.insert((Kind::Cable, path.to_owned()));
                        into.links.extend(links);
                    }
                }
            },
            "assembly" => {
                ensure!(
                    self.assemblies.contains_key(path),
                    "element {path} is not a cable assembly in the built model"
                );
                self.claim_assembly(path, into);
            }
            "crossbar" => {
                ensure!(
                    self.components
                        .as_ref()
                        .and_then(|components| components.kind(path))
                        == Some(ComponentKind::Switch),
                    "crossbar {path} is not a specified switch"
                );
                into.elements.insert((Kind::Crossbar, path.to_owned()));
            }
            "lane" => {
                let (cable, index) = path
                    .rsplit_once('#')
                    .with_context(|| format!("malformed lane reference {path:?}"))?;
                let lanes = self.lanes.get(cable).with_context(|| {
                    format!("lane selector {path}: {cable} is not a cable assembly with lanes")
                })?;
                let wanted: Vec<usize> = if index == "*" {
                    (0..lanes.len()).collect()
                } else {
                    let index: usize = index
                        .parse()
                        .with_context(|| format!("lane selector {path}: index is not a number"))?;
                    ensure!(
                        index < lanes.len(),
                        "lane selector {path}: assembly {cable} has {} lanes",
                        lanes.len()
                    );
                    vec![index]
                };
                for index in wanted {
                    let (port, link) = &lanes[index];
                    let link = link.with_context(|| {
                        format!("lane {index} of assembly {cable} ({port}) carries no link")
                    })?;
                    into.elements.insert((Kind::Lane, port.clone()));
                    into.links.insert(link);
                }
            }
            other => bail!("unsupported element reference kind {other:?}"),
        }
        Ok(())
    }

    /// The enclosing element an allow-list entry on `outer` also covers.
    fn covers(&self, allowed: &Element, element: &Element) -> bool {
        covers_literal_element(allowed, element)
            || matches!((allowed.0, element.0), (Kind::Assembly, Kind::Lane))
                && self
                    .lane_assembly
                    .get(&element.1)
                    .is_some_and(|assembly| *assembly == allowed.1)
    }
}

fn covers_literal_element(allowed: &Element, element: &Element) -> bool {
    allowed == element
        || match (allowed.0, element.0) {
            (Kind::Switch, Kind::Crossbar) => allowed.1 == element.1,
            (Kind::Rack, Kind::Switch | Kind::Crossbar) => {
                element.1.starts_with(&format!("{}/", allowed.1))
            }
            _ => false,
        }
}

/// The closure rule: a plane that claims a link also claims the switch (and its crossbar) at each
/// non-endpoint end of it. Returns, per pulled-in element, the links that pulled it in.
fn close_over_links(
    topology: &Topology<'_>,
    members: &mut Members,
    rule: ClosureRule,
) -> BTreeMap<Element, BTreeSet<usize>> {
    let mut pulled = BTreeMap::<Element, BTreeSet<usize>>::new();
    if rule == ClosureRule::Skip {
        return pulled;
    }
    for &link in &members.links {
        for switch in topology.switch_ends(link) {
            for kind in [Kind::Switch, Kind::Crossbar] {
                let element = (kind, switch.to_owned());
                if !members.elements.contains(&element) {
                    pulled.entry(element).or_default().insert(link);
                }
            }
        }
    }
    for element in pulled.keys() {
        members.elements.insert(element.clone());
    }
    pulled
}

/// The authored contract.
#[derive(Clone)]
struct ContractSpec<'a> {
    name: &'a str,
    planes: Vec<String>,
    disjoint: BTreeSet<Kind>,
    allow: Vec<String>,
    severity: IsolationSeverity,
    judge_endpoint_local: bool,
    min_planes: Option<u32>,
    max_planes_lost: Option<u32>,
    endpoints: Vec<String>,
    failure_kinds: BTreeSet<Kind>,
    clauses: Vec<&'a ConstraintObligation>,
}

#[derive(Clone)]
struct PlaneSpec<'a> {
    elements: Vec<String>,
    scoped: Vec<&'a plane_members::ScopedClause>,
    domain: Option<&'a str>,
    clauses: Vec<&'a ConstraintObligation>,
}

fn text<'a>(clause: &'a ConstraintObligation, what: &str) -> Result<&'a str> {
    match &clause.value {
        ConstraintValue::Text(value) => Ok(value),
        _ => bail!("{what} requires text"),
    }
}

fn list<'a>(clause: &'a ConstraintObligation, what: &str) -> Result<&'a [String]> {
    match &clause.value {
        ConstraintValue::Alternatives(values) => Ok(values),
        _ => bail!("{what} requires a list"),
    }
}

fn read_planes<'a>(
    constraints: &'a ConstraintSet,
    scoped: &'a [plane_members::ScopedClause],
) -> Result<BTreeMap<&'a str, PlaneSpec<'a>>> {
    let mut planes: BTreeMap<&str, PlaneSpec<'_>> = constraints
        .planes
        .keys()
        .map(|name| {
            (
                name.as_str(),
                PlaneSpec {
                    elements: Vec::new(),
                    scoped: Vec::new(),
                    domain: None,
                    clauses: Vec::new(),
                },
            )
        })
        .collect();
    for clause in constraints
        .obligations
        .iter()
        .filter(|o| o.kind == ObjectKind::Plane)
    {
        let plane = planes
            .get_mut(clause.target.as_str())
            .context("clause on an undeclared plane")?;
        plane.clauses.push(clause);
        match clause.property {
            P::PlaneElements => plane
                .elements
                .extend(list(clause, "RT_PLANE_ELEMENTS")?.to_vec()),
            P::PlaneFromDomain => {
                let domain = text(clause, "RT_PLANE_FROM_DOMAIN")?;
                ensure!(
                    plane.domain.is_none_or(|old| old == domain),
                    "plane {} has conflicting RT_PLANE_FROM_DOMAIN",
                    clause.target
                );
                plane.domain = Some(domain);
            }
            _ => bail!("invalid typed plane obligation"),
        }
    }
    for group in scoped {
        let clause = &group.1;
        let plane = planes
            .get_mut(clause.target.as_str())
            .context("clause on an undeclared plane")?;
        ensure!(
            !list(clause, "RT_PLANE_ELEMENTS")?.is_empty(),
            "scoped plane has no elements"
        );
        plane.clauses.push(clause);
        plane.scoped.push(group);
    }
    for (name, plane) in &planes {
        ensure!(
            !plane.elements.is_empty() || !plane.scoped.is_empty() || plane.domain.is_some(),
            "plane {name} has no members: it requires RT_PLANE_ELEMENTS or RT_PLANE_FROM_DOMAIN"
        );
    }
    Ok(planes)
}

/// The fallback's original placed view. The contracted path keeps the same authored references
/// without rendering every placed member before it can prove eligible ranges.
fn placed_planes<'a>(
    model: &Model,
    planes: &BTreeMap<&'a str, PlaneSpec<'a>>,
) -> Result<BTreeMap<&'a str, PlaneSpec<'a>>> {
    let mut placed = planes.clone();
    let mut ranges = BTreeMap::new();
    for plane in placed.values_mut() {
        for (terms, clause) in std::mem::take(&mut plane.scoped) {
            for &term in terms {
                if let std::collections::btree_map::Entry::Vacant(slot) = ranges.entry(term) {
                    slot.insert(plane_members::ranges(model, term)?);
                }
            }
            let placement: Vec<_> = terms.iter().flat_map(|term| &ranges[term]).collect();
            plane_members::visit(model, &placement, clause, &mut plane.elements)?;
        }
    }
    Ok(placed)
}

fn read_contracts<'a>(
    constraints: &'a ConstraintSet,
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
) -> Result<Vec<ContractSpec<'a>>> {
    let mut contracts = Vec::new();
    for name in constraints.contracts.keys() {
        let mut spec = ContractSpec {
            name,
            planes: Vec::new(),
            disjoint: BTreeSet::new(),
            allow: Vec::new(),
            severity: IsolationSeverity::Error,
            judge_endpoint_local: false,
            min_planes: None,
            max_planes_lost: None,
            endpoints: Vec::new(),
            failure_kinds: [
                Kind::Switch,
                Kind::Crossbar,
                Kind::Cable,
                Kind::Assembly,
                Kind::Lane,
            ]
            .into_iter()
            .collect(),
            clauses: Vec::new(),
        };
        let mut kinds_seen = false;
        let mut have_planes = false;
        let mut severity_seen = None;
        for clause in constraints
            .obligations
            .iter()
            .filter(|o| o.kind == ObjectKind::Contract && &o.target == name)
        {
            spec.clauses.push(clause);
            let result: Result<()> = (|| {
                match clause.property {
                    P::ContractPlanes => {
                        have_planes = true;
                        spec.planes = list(clause, "RT_CONTRACT_PLANES")?.to_vec();
                    }
                    P::ContractDisjoint => {
                        for kind in list(clause, "RT_CONTRACT_DISJOINT")? {
                            spec.disjoint
                                .insert(Kind::parse(kind, "RT_CONTRACT_DISJOINT")?);
                        }
                    }
                    P::ContractAllowShared => spec
                        .allow
                        .extend(list(clause, "RT_CONTRACT_ALLOW_SHARED")?.to_vec()),
                    P::ContractSeverity => {
                        let severity = match text(clause, "RT_CONTRACT_SEVERITY")? {
                            "error" => IsolationSeverity::Error,
                            "warning" => IsolationSeverity::Warning,
                            other => bail!(
                                "RT_CONTRACT_SEVERITY {other:?} must be \"error\" or \"warning\""
                            ),
                        };
                        ensure!(
                            severity_seen.is_none_or(|old| old == severity),
                            "conflicting RT_CONTRACT_SEVERITY on contract {name}"
                        );
                        severity_seen = Some(severity);
                        spec.severity = severity;
                    }
                    P::ContractJudgeEndpointLocal => {
                        spec.judge_endpoint_local =
                            match text(clause, "RT_CONTRACT_JUDGE_ENDPOINT_LOCAL")? {
                                "true" => true,
                                "false" => false,
                                other => bail!(
                                    "RT_CONTRACT_JUDGE_ENDPOINT_LOCAL {other:?} must be \"true\" \
                                     or \"false\""
                                ),
                            }
                    }
                    P::ContractMinPlanes | P::ContractMaxPlanesLost => {
                        let ConstraintValue::Unsigned(value) = &clause.value else {
                            bail!("{} requires an integer", clause.property.name())
                        };
                        let value =
                            u32::try_from(*value).context("plane count does not fit in 32 bits")?;
                        if clause.property == P::ContractMinPlanes {
                            ensure!(
                                spec.min_planes.is_none_or(|old| old == value),
                                "conflicting RT_CONTRACT_MIN_PLANES on contract {name}"
                            );
                            spec.min_planes = Some(value);
                        } else {
                            ensure!(
                                spec.max_planes_lost.is_none_or(|old| old == value),
                                "conflicting RT_CONTRACT_MAX_PLANES_LOST on contract {name}"
                            );
                            spec.max_planes_lost = Some(value);
                        }
                    }
                    P::ContractEndpoints => spec
                        .endpoints
                        .extend(list(clause, "RT_CONTRACT_ENDPOINTS")?.to_vec()),
                    P::ContractFailureKinds => {
                        if !kinds_seen {
                            spec.failure_kinds.clear();
                            kinds_seen = true;
                        }
                        for kind in list(clause, "RT_CONTRACT_FAILURE_KINDS")? {
                            let kind = Kind::parse(kind, "RT_CONTRACT_FAILURE_KINDS")?;
                            ensure!(
                                kind != Kind::Rack,
                                "RT_CONTRACT_FAILURE_KINDS rack and feed failures are not \
                                 enumerated yet"
                            );
                            spec.failure_kinds.insert(kind);
                        }
                    }
                    _ => bail!("invalid typed contract obligation"),
                }
                Ok(())
            })();
            result.with_context(|| {
                format!("plane contract {name}: {}", clause.source_description())
            })?;
        }
        ensure!(
            have_planes,
            "plane contract {name} requires RT_CONTRACT_PLANES"
        );
        ensure!(
            !spec.planes.is_empty(),
            "plane contract {name} requires at least one plane"
        );
        ensure!(
            spec.min_planes
                .is_none_or(|k| k as usize <= spec.planes.len()),
            "plane contract {name}: RT_CONTRACT_MIN_PLANES {} exceeds its {} plane(s)",
            spec.min_planes.unwrap_or(0),
            spec.planes.len()
        );
        for plane in &spec.planes {
            ensure!(
                planes.contains_key(plane.as_str()),
                "plane contract {name} names undeclared plane {plane}"
            );
        }
        contracts.push(spec);
    }
    let judged_planes: BTreeSet<&str> = contracts
        .iter()
        .flat_map(|c| c.planes.iter().map(String::as_str))
        .collect();
    for name in planes.keys() {
        ensure!(
            judged_planes.contains(name),
            "plane {name} is in no contract: a plane is judged only inside a contract"
        );
    }
    Ok(contracts)
}

enum PlaneCell {
    Switch,
    Rack,
    Cable,
}

fn plane_cell(path: &str, kind: Option<ComponentKind>) -> Result<PlaneCell> {
    match kind {
        Some(ComponentKind::Switch) => Ok(PlaneCell::Switch),
        Some(ComponentKind::Rack) => Ok(PlaneCell::Rack),
        Some(ComponentKind::Cable | ComponentKind::Assembly) => Ok(PlaneCell::Cable),
        Some(ComponentKind::Computer) => bail!(
            "element {path} is an endpoint: endpoints are never plane elements, \
             planes connect them"
        ),
        Some(other) => bail!(
            "element {path} is a {other:?}; planes own switches, crossbars, cables, \
             assemblies, lanes and racks"
        ),
        None => bail!(
            "element {path} has no component specification; list specified switch, \
             cable, assembly or rack cells, not hierarchy wrappers"
        ),
    }
}

/// The finest disallowed shared element is reported once.
fn shared_elements<'a>(
    closed: &'a BTreeMap<String, Members>,
    allowed: &Members,
    contract: &ContractSpec<'_>,
    covers: impl Fn(&Element, &Element) -> bool,
    lanes: &BTreeMap<&str, Vec<(String, Option<usize>)>>,
) -> Vec<(&'a Element, Vec<&'a str>)> {
    // Sharing (4.1): invert to element -> planes.
    let mut owners = BTreeMap::<&Element, Vec<&str>>::new();
    for (plane, set) in closed {
        for element in &set.elements {
            owners.entry(element).or_default().push(plane);
        }
    }
    let shared: BTreeMap<&Element, &Vec<&str>> = owners
        .iter()
        .filter(|(element, planes)| {
            planes.len() >= 2
                && judged(&contract.disjoint, element.0)
                && !allowed.elements.iter().any(|allow| covers(allow, element))
        })
        .map(|(element, planes)| (*element, planes))
        .collect();
    shared
        .iter()
        .filter(|(element, planes)| {
            // The finest shared element is reported once: a crossbar is its switch's only
            // crossbar here, and a shared assembly whose lanes are shared with the same planes
            // is reported as those lanes.
            match element.0 {
                Kind::Crossbar => !shared
                    .get(&(Kind::Switch, element.1.clone()))
                    .is_some_and(|s| *s == **planes),
                Kind::Assembly => !lanes.get(element.1.as_str()).is_some_and(|lanes| {
                    lanes.iter().any(|(port, _)| {
                        shared
                            .get(&(Kind::Lane, port.clone()))
                            .is_some_and(|s| *s == **planes)
                    })
                }),
                _ => true,
            }
        })
        .map(|(element, planes)| (*element, (*planes).clone()))
        .collect()
}

/// Read the seed switches of a root domain's directly declared terminals.
/// Each query follows that terminal's physical lane, including through passive
/// mappings. Domains with nested declarations need the term-run adapter.
pub fn term_plane_seeds(
    cx: &crate::build::BuildCx<'_>,
    plane: &str,
    domain: &str,
) -> Result<Option<BTreeSet<String>>> {
    let Some(members) = term_plane_members(cx, domain)? else {
        return Ok(None);
    };
    term_plane_switches(cx, plane, domain, &members, |start| {
        crate::build::wiring::lane_path(cx, start)
    })
}

fn selected_plane_members(
    model: &fabric_model::normalized::Model,
    domain: &str,
) -> Result<Option<Vec<String>>> {
    let key = crate::verilog_hops::named_domain_key(domain);
    use crate::build::domains::{inspect_domain, member_order};
    Ok(
        inspect_domain(model, model, &key, usize::MAX)?.map(|(_, mut members)| {
            members.sort_by(|a, b| member_order(a, b));
            members
        }),
    )
}

fn term_plane_members(cx: &crate::build::BuildCx<'_>, domain: &str) -> Result<Option<Vec<String>>> {
    use crate::build::{
        constraints::Whole,
        domains::{ClassBody, Domains},
    };

    let key = crate::verilog_hops::named_domain_key(domain);
    let domains = cx.get::<Domains>(Whole)?;
    let Some(class) = domains
        .classes
        .iter()
        .find(|class| class.context.is_empty() && class.first_key == key)
    else {
        return Ok(None);
    };
    let root = cx.ids().root();
    let members = match &class.body {
        ClassBody::Listed(members) => members.clone(),
        ClassBody::Decl(index) => {
            let decl = &domains.decls[*index];
            if decl.term != root || !decl.includes.is_empty() {
                return Ok(None);
            }
            decl.own.ordered_paths()
        }
    };
    Ok(Some(members))
}

fn term_plane_switches(
    cx: &crate::build::BuildCx<'_>,
    plane: &str,
    domain: &str,
    members: &[String],
    mut walk: impl FnMut(&Pinned) -> Result<Option<LanePath>>,
) -> Result<Option<BTreeSet<String>>> {
    use crate::build::{
        constraints::{render_chain, resolve, term_of, Whole},
        flat_order::{FlatVertexKey, Seq},
        wiring::{terms_along, Locator},
    };

    let root = cx.ids().root();
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let locator = Locator::new(cx);
    let mut seeds = BTreeSet::new();
    for terminal in members {
        DOMAIN_SEED_PREFLIGHTS.with(|count| count.set(count.get() + 1));
        let resolved = resolve(cx, terminal)?;
        let at = resolved.as_ref().filter(|at| {
            order
                .device(term_of(cx.ids(), &at.chain))
                .is_some_and(|device| {
                    device.seq == Seq::Compute
                        && device
                            .slots
                            .get(&at.tail)
                            .is_some_and(|&slot| slot < device.ports)
                })
        });
        let Some(at) = at else {
            bail!("plane {plane}: domain member {terminal} is not an endpoint terminal");
        };
        let chain: Vec<_> = at.chain.iter().map(|&(_, cell)| cell).collect();
        let start = locator.terminal(&chain, &at.tail)?;
        let Some(lane) = walk(&start)? else {
            continue;
        };
        let terms = terms_along(cx, root, &lane.end.chain);
        let Some(peer) = order.device(*terms.last().expect("a connected part")) else {
            return Ok(None);
        };
        if peer.seq == Seq::Switch {
            // A routed lane ends at the exporting switch. Its internal chip
            // links remain part of the physical graph used by the cut checks.
            let chain: Vec<_> = terms.into_iter().zip(lane.end.chain).collect();
            seeds.insert(render_chain(cx.ids(), &chain));
        }
    }
    ensure!(
        !seeds.is_empty(),
        "plane {plane}: domain {domain} reaches no switch"
    );
    Ok(Some(seeds))
}

/// Collect the physical routes reachable from the declared endpoint pins and seed switches.
/// Every switch port is followed, including links crossing into a competing plane. The
/// ordinary route reader resolves each cable placement once and supplies its assembly lanes.
/// Explicit cable claims also supply their complete routes, without seeding another region.
fn analyze_term_routes(
    cx: &crate::build::BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
    contract: &ContractSpec<'_>,
) -> Result<Option<ContractAnalysis>> {
    use crate::build::{
        constraints::{resolve, term_of, Whole},
        flat_order::FlatVertexKey,
        wiring::{render_chain, Locator},
    };

    let root = cx.ids().root();
    let src = ModelSource::new(model, model);
    let mut lanes = ClosedLanes::new(&src, Some(model));
    let locator = Locator::new(cx);
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let resolve_port = |port: &str, member: bool| {
        let Some(at) = resolve(cx, port)? else {
            return Ok(None);
        };
        let Some(device) = order.device(term_of(cx.ids(), &at.chain)) else {
            return Ok(None);
        };
        if member
            && (device.seq != Seq::Compute
                || device
                    .slots
                    .get(&at.tail)
                    .is_none_or(|&pin| pin >= device.ports))
        {
            return Ok(None);
        }
        let chain: Vec<_> = at.chain.iter().map(|&(_, cell)| cell).collect();
        let owner = render_chain(cx, root, &chain);
        Ok(Some((
            device.seq,
            owner,
            locator.terminal(&chain, &at.tail)?,
        )))
    };
    let port = |path: &str| resolve_port(path, false);
    let member = |path: &str| resolve_port(path, true);
    let switch_terminals = |switch: &str| {
        let Some(at) = resolve(cx, switch)? else {
            return Ok(None);
        };
        let Some(device) = order.device(term_of(cx.ids(), &at.chain)) else {
            return Ok(None);
        };
        Ok(Some(packet_terminal_paths(switch, device)))
    };
    let run = |mut seeds: RouteSeeds, lanes: &mut ClosedLanes<'_, ModelSource<'_>>| {
        seeds.listed = listed_term_claims(&src, planes, contract, |path| {
            let Some(at) = resolve(cx, path)?.filter(|at| at.tail.is_empty()) else {
                return Ok(None);
            };
            let kind = crate::build::wiring::WireSource::kind(cx, term_of(cx.ids(), &at.chain))?;
            Ok(kind.map(|kind| (at.chain.into_iter().map(|(_, cell)| cell).collect(), kind)))
        })?;
        seeds.explicit_endpoints = endpoints::owners(
            &src,
            &contract.endpoints,
            |path| {
                Ok(resolve(cx, path)?
                    .filter(|at| at.tail.is_empty())
                    .map(|at| at.chain.into_iter().map(|(_, cell)| cell).collect()))
            },
            |term| order.device(term),
        )?;
        analyze_route_topology(
            &src,
            lanes,
            planes,
            contract,
            seeds,
            &port,
            &switch_terminals,
            None,
        )
    };
    let grouped =
        domain_seeds::prepare(model, &src, planes, contract, &member).and_then(
            |seeds| match seeds {
                Some(seeds) => run(seeds, &mut lanes),
                None => Ok(None),
            },
        );
    if let Ok(Some(analysis)) = grouped {
        return Ok(Some(analysis));
    }
    // On an unproved box or failed route, retain the old member and route
    // validation order. Its diagnostics name the first authored mistake.
    let mut seed_lanes = ClosedLanes::new(cx, Some(model));
    let mut domains = BTreeMap::new();
    let mut pending = BTreeSet::new();
    let mut terminals = BTreeSet::new();
    for plane in &contract.planes {
        let spec = &planes[plane.as_str()];
        let Some(domain) = spec.domain else {
            continue;
        };
        let members = match term_plane_members(cx, domain)? {
            Some(members) => Some(members),
            None => selected_plane_members(model, domain)?,
        };
        let Some(members) = members else {
            return Ok(None);
        };
        let Some(seeds) =
            term_plane_switches(cx, plane, domain, &members, |start| seed_lanes.walk(start))
                .with_context(|| format!("plane contract {}", contract.name))?
        else {
            return Ok(None);
        };
        pending.extend(seeds);
        terminals.extend(members.iter().cloned());
        domains.insert(crate::verilog_hops::named_domain_key(domain), members);
    }
    drop(seed_lanes);
    run(
        RouteSeeds {
            domains,
            switches: pending,
            terminals,
            ..Default::default()
        },
        &mut lanes,
    )
}

fn packet_terminal_paths(owner: &str, device: &DeviceInfo) -> Vec<String> {
    device
        .slots
        .iter()
        .filter(|(_, slot)| **slot < device.ports)
        .map(|(tail, _)| format!("{owner}/{tail}"))
        .collect()
}

#[derive(Default)]
struct RouteSeeds {
    domains: BTreeMap<String, Vec<String>>,
    switches: BTreeSet<String>,
    terminals: BTreeSet<String>,
    listed: ListedTermClaims,
    explicit_endpoints: BTreeSet<String>,
    compute_ports: BTreeMap<String, String>,
    pins: BTreeSet<Pinned>,
    reciprocal: bool,
}

fn analyze_route_topology(
    src: &ModelSource<'_>,
    lanes: &mut ClosedLanes<'_, ModelSource<'_>>,
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
    contract: &ContractSpec<'_>,
    seeds: RouteSeeds,
    port: impl Fn(&str) -> Result<Option<(Seq, String, Pinned)>>,
    switch_terminals: impl Fn(&str) -> Result<Option<Vec<String>>>,
    evidence: Option<&mut closed_owner::Evidence>,
) -> Result<Option<ContractAnalysis>> {
    use crate::build::{
        routes::{cable_route_starts, routes_from, RouteSelection},
        wiring::{render_chain, render_terminal, terms_along, Step, Structure, WireSource},
    };

    let root = src.root();
    let RouteSeeds {
        domains,
        switches: mut pending,
        mut terminals,
        listed,
        explicit_endpoints,
        mut compute_ports,
        mut pins,
        reciprocal,
    } = seeds;
    let mut switch_ports = BTreeMap::new();
    let mut visited_switches = BTreeSet::new();
    let mut parts = RouteSelection::default();
    if reciprocal {
        parts.retain_witnesses();
    }
    let mut visited_pins = BTreeSet::new();
    while !pins.is_empty() || !terminals.is_empty() || !pending.is_empty() {
        if let Some(start) = pins.pop_first() {
            if !visited_pins.insert(start.clone()) {
                continue;
            }
            let walked = if reciprocal {
                lanes.walk_reversible(&start)?
            } else {
                lanes.walk(&start)?.map(|lane| (lane, false))
            };
            let Some((lane, reversible)) = walked else {
                continue;
            };
            let end = render_terminal(src, root, &lane.end)?;
            let Some((seq, owner, typed_end)) = port(&end)? else {
                return Ok(None);
            };
            if seq == Seq::Switch && !visited_switches.contains(&owner) {
                pending.insert(owner);
            }
            let mut proved_both_starts = false;
            if reversible && typed_end == lane.end && !visited_pins.contains(&lane.end) {
                // A cable can enqueue a terminal before we have visited its
                // switch. The omitted reverse would discover that switch.
                let origin = render_terminal(src, root, &start).and_then(|name| port(&name));
                if let Ok(Some((seq, owner, typed_start))) = origin {
                    if typed_start == start {
                        visited_pins.insert(lane.end.clone());
                        proved_both_starts = true;
                        RECIPROCAL_LANES.with(|count| count.set(count.get() + 1));
                        if seq == Seq::Switch && !visited_switches.contains(&owner) {
                            pending.insert(owner);
                        }
                    }
                }
            }
            for step in &lane.steps {
                if !parts.remember(step) {
                    continue;
                }
                if let Step::Segment { cable, .. } = step {
                    let name = render_chain(src, root, cable);
                    pins.extend(cable_route_starts(src, cable, &name)?);
                }
            }
            if reciprocal
                && terms_along(src, root, &start.chain)
                    .last()
                    .is_some_and(|term| {
                        src.kind(*term)
                            .is_ok_and(|kind| kind.is_some_and(|kind| kind.is_device()))
                    })
            {
                parts.observe_complete(&lane);
            }
            if proved_both_starts {
                // Each crossed face can only follow a prefix or suffix of this reciprocal
                // walk. All its route parts and both device ends are already selected.
                // Resolve the cable starts first so other lanes of those parts are retained.
                for step in &lane.steps {
                    let Step::Crossing { panel, from, to } = step else {
                        continue;
                    };
                    for &pin in [from, to] {
                        let start = Pinned {
                            chain: panel.clone(),
                            pin,
                        };
                        if pins.remove(&start) && visited_pins.insert(start) {
                            PROVED_PANEL_STARTS.with(|count| count.set(count.get() + 1));
                        }
                    }
                }
            }
            continue;
        }
        if let Some(terminal) = terminals.pop_first() {
            let Some((seq, owner, pin)) = port(&terminal)? else {
                return Ok(None);
            };
            match seq {
                Seq::Compute => compute_ports.insert(terminal, owner),
                Seq::Switch => switch_ports.insert(terminal, owner),
            };
            pins.insert(pin);
            continue;
        }
        let switch = pending.pop_first().expect("a pending switch");
        if !visited_switches.insert(switch.clone()) {
            continue;
        }
        let Some(ports) = switch_terminals(&switch)? else {
            return Ok(None);
        };
        terminals.extend(ports);
    }
    lanes.release_placed_regions();
    // Listed cables add their routes to the projection without seeding another plane closure.
    // Preserve the terminal order for these possibly unvisited paths and their errors.
    let listed_starts: BTreeSet<_> = listed
        .starts
        .into_iter()
        .filter(|start| !visited_pins.contains(start))
        .collect();
    for start in &listed_starts {
        if let Some(lane) = lanes.walk(start)? {
            for step in &lane.steps {
                parts.remember(step);
            }
        }
    }
    let routes = match parts.finish(src) {
        Some(parts) => {
            drop(visited_pins);
            drop(listed_starts);
            parts.expand(src)?
        }
        None => {
            ROUTE_RETRACES
                .with(|count| count.set(count.get() + visited_pins.len() + listed_starts.len()));
            visited_pins.extend(listed_starts);
            routes_from(src, &visited_pins.into_iter().collect::<Vec<_>>())?.0
        }
    };
    for connection in &routes.connections {
        for terminal in [&connection.src_path, &connection.dst_path] {
            if compute_ports.contains_key(terminal) || switch_ports.contains_key(terminal) {
                continue;
            }
            let Some((seq, owner, _)) = port(terminal)? else {
                return Ok(None);
            };
            match seq {
                Seq::Compute => compute_ports.insert(terminal.clone(), owner),
                Seq::Switch => switch_ports.insert(terminal.clone(), owner),
            };
        }
    }
    PLACED_ROUTE_ROWS.with(|count| count.set(count.get() + routes.connections.len()));
    let topology = Topology::from_routes(
        &routes.connections,
        &domains,
        Some(ComponentKinds::Placed(&listed.components)),
        switch_ports,
        compute_ports,
        explicit_endpoints,
        &routes.cable_assemblies,
    );
    analyze_with_evidence(&topology, planes, contract, ClosureRule::Claim, evidence).map(Some)
}

#[derive(Default)]
struct ListedTermClaims {
    components: BTreeMap<String, ComponentKind>,
    starts: Vec<crate::build::wiring::Pinned>,
}

/// Find the typed placed parts and the cable terminals selected by listed claims.
fn listed_term_claims(
    src: &ModelSource<'_>,
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
    contract: &ContractSpec<'_>,
    resolve: impl Fn(&str) -> Result<Option<(Vec<crate::build::LocalCell>, ComponentKind)>>,
) -> Result<ListedTermClaims> {
    use crate::build::routes::cable_route_starts;

    let mut components = BTreeMap::new();
    let mut cables = BTreeSet::new();
    for element in contract
        .planes
        .iter()
        .flat_map(|plane| &planes[plane.as_str()].elements)
        .chain(&contract.allow)
    {
        let Some((kind, path)) = element.split_once(':') else {
            continue;
        };
        match kind {
            "cell" | "crossbar" => {
                if let Some((_, kind)) = resolve(path)? {
                    components.insert(path.to_owned(), kind);
                    if matches!(kind, ComponentKind::Cable | ComponentKind::Assembly) {
                        cables.insert(path);
                    }
                }
            }
            "assembly" => {
                cables.insert(path);
            }
            "lane" => {
                if let Some((cable, _)) = path.rsplit_once('#') {
                    cables.insert(cable);
                }
            }
            _ => {}
        }
    }

    let mut starts = Vec::new();
    for cable in cables {
        let Some((chain, ComponentKind::Cable)) = resolve(cable)? else {
            continue;
        };
        starts.extend(cable_route_starts(src, &chain, cable)?);
    }
    Ok(ListedTermClaims { components, starts })
}

/// Compose plane contracts from their typed members and physical routes.
pub(crate) fn compose_term_contracts(
    cx: &crate::build::BuildCx<'_>,
    evaluated: &fabric_verilog::constraints::Evaluated,
    model: &fabric_model::normalized::Model,
    scoped: Option<&plane_members::Plan>,
) -> Result<Option<IsolationConstraints>> {
    let Some(scoped) = scoped else {
        return Ok(None);
    };
    let constraints = &evaluated.root;
    constraints.validate_source_origins()?;
    let planes = read_planes(constraints, &scoped.clauses)?;
    let contracts = read_contracts(constraints, &planes)?;
    let mut analyses = Vec::new();
    let mut placed = None;
    for contract in &contracts {
        if contract
            .planes
            .iter()
            .all(|name| planes[name.as_str()].domain.is_none())
        {
            use crate::build::{constraints::Whole, flat_order::FlatVertexKey};
            let order = cx.get::<FlatVertexKey>(Whole)?;
            if let Some(verdict) =
                closed_owner::fold(model, &planes, contract, |term| order.device(term))?
            {
                analyses.push(verdict);
                continue;
            }
        }
        if !scoped.clauses.is_empty() && placed.is_none() {
            placed = Some(placed_planes(model, &planes)?);
        }
        let Some(analysis) =
            analyze_term_routes(cx, model, placed.as_ref().unwrap_or(&planes), contract)?
        else {
            return Ok(None);
        };
        analyses.push((analysis.findings, analysis.record));
    }
    let mut accepted = IsolationConstraints::default();
    for ((findings, record), contract) in analyses.into_iter().zip(&contracts) {
        accept_contract(
            findings,
            contract,
            &planes,
            constraints,
            &mut accepted.findings,
        )?;
        accepted.contracts.push(record);
    }
    Ok(Some(accepted))
}

/// Check the saved effective switch inventory and its packet forwarding. An
/// unrelated changed owner may contribute only to disjoint components.
pub fn saved_inherited_switch_layout_holds(
    stored: &crate::model_store::StoredModel,
    graph: &mut crate::term_graph::local_graph::LocalGraphs,
) -> Result<bool> {
    let Some(scopes) = inherited_wires::scopes(&stored.model, graph) else {
        return Ok(false);
    };
    saved_switches::holds(stored, graph, &scopes)
}

/// Replay declared plane contracts against the routed terminals and typed components of a seal.
/// Every endpoint and switch is resolved from the typed bindings and the physical nets.
pub fn compose_saved_contracts(
    stored: &crate::model_store::StoredModel,
) -> Result<Option<IsolationConstraints>> {
    compose_saved_contracts_with(stored, true)
}

/// Run the same reader using the original root walk for every lane.
#[doc(hidden)]
pub fn compose_saved_contracts_without_lane_sharing(
    stored: &crate::model_store::StoredModel,
) -> Result<Option<IsolationConstraints>> {
    compose_saved_contracts_with(stored, false)
}

fn compose_saved_contracts_with(
    stored: &crate::model_store::StoredModel,
    share_lanes: bool,
) -> Result<Option<IsolationConstraints>> {
    use crate::build::{
        flat_order::device_info_of,
        internal::LocalPin,
        wiring::{render_chain, render_terminal, terms_along},
        LocalCell,
    };
    use fabric_model::normalized::Table;

    let model = &stored.model;
    if !crate::build::power_budget::rack_unit_contexts_preserve_wiring(model) {
        return Ok(None);
    }
    let capture = crate::build::scoped::evaluation_capture::Capture::read(stored)?;
    let constraints = if stored.producer.contains_key("constraints") {
        stored.constraint_declarations()?
    } else {
        capture
            .as_ref()
            .map(|capture| capture.declarations())
            .transpose()?
            .flatten()
    };
    let Some(constraints) = constraints else {
        return Ok(None);
    };
    if constraints.contracts.is_empty() {
        return Ok(None);
    }
    let Some(wiring) = crate::verilog_wiring::replay_saved(stored, &constraints)? else {
        return Ok(None);
    };
    let has_internal = model.rows.keys().any(|key| {
        matches!(
            key.table,
            Table::TopoInstances | Table::TopoLogicalLinks | Table::TopoDeviceForwarding
        )
    });
    let inherited = !model.variant_contexts.is_empty();
    if inherited && !has_internal {
        return Ok(None);
    }
    if has_internal {
        use crate::term_graph::{
            hold_to_derivation,
            local_graph::{
                rows_with_logical_incidence, separated_saved_packet_incidence, LocalGraphs,
            },
        };
        if !model.placement_overrides.is_empty() {
            return Ok(None);
        }
        let logical = model
            .rows
            .keys()
            .any(|row| row.table == Table::TopoLogicalLinks);
        if !logical
            && model
                .rows
                .keys()
                .any(|row| row.table == Table::TopoDeviceForwarding)
        {
            return Ok(None);
        }
        if inherited && logical {
            return Ok(None);
        }
        if logical || inherited {
            hold_to_derivation(stored)?;
        }
        let rows = rows_with_logical_incidence(model, &stored.graph)?;
        let mut graph = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
        let holds = if logical {
            separated_saved_packet_incidence(stored, &graph)?
        } else if inherited {
            saved_inherited_switch_layout_holds(stored, &mut graph)?
        } else {
            saved_switches::holds(stored, &mut graph, &inherited_wires::Scopes::default())?
        };
        if !holds {
            return Ok(None);
        }
        if !logical && !inherited {
            hold_to_derivation(stored)?;
        }
    }
    constraints.validate_source_origins()?;
    let scoped = match capture {
        Some(capture) => {
            let Some(scoped) = capture.replay_isolation_members(model)? else {
                return Ok(None);
            };
            scoped
        }
        None => Vec::new(),
    };
    let planes = read_planes(&constraints, &scoped)?;
    let contracts = read_contracts(&constraints, &planes)?;
    let reader = PanelWires::new(model);
    let src = ModelSource::new(model, model);
    let mut lanes = ClosedLanes::new(&src, share_lanes.then_some(model));
    let root = model.root;
    let bindings = &stored.bindings;
    let mut devices = BTreeMap::new();
    let mut kinds = BTreeMap::new();
    for id in bindings.terms.values() {
        if let std::collections::btree_map::Entry::Vacant(entry) = devices.entry(id) {
            let bound = crate::verilog_persistence::bound_from_tables(
                &bindings.specifications,
                &bindings.bindings,
                id,
            )?;
            kinds.insert(id, bound.specification.kind);
            entry.insert(device_info_of(&bound)?);
        }
    }
    let device_type =
        |term: fabric_model::normalized::TermKey| devices.get(bindings.terms.get(&term)?)?.as_ref();
    let device_at = |chain: &[LocalCell]| device_type(*terms_along(&src, root, chain).last()?);
    let terminal = |path: &str| -> Result<Option<(Seq, String, Pinned)>> {
        let Some((chain, pin)) = reader.port_terminal(path)? else {
            return Ok(None);
        };
        let Some(device) = device_at(&chain) else {
            return Ok(None);
        };
        let (_, name) = path
            .rsplit_once('/')
            .context("a port has no device owner")?;
        if device
            .slots
            .get(name)
            .is_none_or(|slot| *slot >= device.ports)
        {
            return Ok(None);
        }
        let owner = render_chain(&src, root, &chain);
        Ok(Some((
            device.seq,
            owner,
            Pinned {
                chain,
                pin: LocalPin(pin),
            },
        )))
    };
    let switch_terminals = |owner: &str| {
        Ok(reader
            .chain_of(&[], owner)
            .and_then(|chain| device_at(&chain))
            .filter(|device| device.seq == Seq::Switch)
            .map(|device| packet_terminal_paths(owner, device)))
    };

    let mut accepted = IsolationConstraints::default();
    let mut placed = None;
    for contract in &contracts {
        if share_lanes
            && contract
                .planes
                .iter()
                .all(|name| planes[name.as_str()].domain.is_none())
        {
            if let Some((findings, record)) =
                closed_owner::fold(model, &planes, contract, device_type)?
            {
                accept_contract(
                    findings,
                    contract,
                    &planes,
                    &constraints,
                    &mut accepted.findings,
                )?;
                accepted.contracts.push(record);
                continue;
            }
        }
        if !scoped.is_empty() && placed.is_none() {
            placed = Some(placed_planes(model, &planes)?);
        }
        let fallback = placed.as_ref().unwrap_or(&planes);
        let run = |mut seeds: RouteSeeds, lanes: &mut ClosedLanes<'_, ModelSource<'_>>| {
            seeds.listed = listed_term_claims(&src, fallback, contract, |path| {
                let Some(chain) = reader.chain_of(&[], path) else {
                    return Ok(None);
                };
                let term = terms_along(&src, root, &chain).last().copied();
                let kind = term
                    .and_then(|term| bindings.terms.get(&term))
                    .and_then(|id| kinds.get(id));
                Ok(kind.map(|kind| (chain, *kind)))
            })?;
            seeds.explicit_endpoints = endpoints::owners(
                &src,
                &contract.endpoints,
                |path| Ok(reader.chain_of(&[], path)),
                device_type,
            )?;
            analyze_route_topology(
                &src,
                lanes,
                fallback,
                contract,
                seeds,
                &terminal,
                &switch_terminals,
                None,
            )
        };
        let grouped = share_lanes
            .then(|| {
                domain_seeds::prepare(model, &src, fallback, contract, &terminal).and_then(
                    |seeds| match seeds {
                        Some(seeds) => run(seeds, &mut lanes),
                        None => Ok(None),
                    },
                )
            })
            .and_then(Result::ok)
            .flatten();
        let analysis = if let Some(analysis) = grouped {
            analysis
        } else {
            let mut seeds = RouteSeeds::default();
            for plane in &contract.planes {
                let spec = &fallback[plane.as_str()];
                let Some(domain) = spec.domain else { continue };
                let Some(members) = selected_plane_members(model, domain)? else {
                    return Ok(None);
                };
                let mut switches = BTreeSet::new();
                for member in &members {
                    DOMAIN_SEED_PREFLIGHTS.with(|count| count.set(count.get() + 1));
                    let Some((Seq::Compute, _, pin)) = terminal(member)? else {
                        return Ok(None);
                    };
                    if let Some(lane) = lanes.walk(&pin)? {
                        let end = render_terminal(&src, root, &lane.end)?;
                        let Some((seq, owner, _)) = terminal(&end)? else {
                            return Ok(None);
                        };
                        if seq == Seq::Switch {
                            switches.insert(owner);
                        }
                    }
                }
                ensure!(
                    !switches.is_empty(),
                    "plane {plane}: domain {domain} reaches no switch"
                );
                seeds.switches.extend(switches);
                seeds.terminals.extend(members.iter().cloned());
                seeds
                    .domains
                    .insert(crate::verilog_hops::named_domain_key(domain), members);
            }
            let Some(analysis) = run(seeds, &mut lanes)? else {
                return Ok(None);
            };
            analysis
        };
        accept_contract(
            analysis.findings,
            contract,
            &planes,
            &constraints,
            &mut accepted.findings,
        )?;
        accepted.contracts.push(analysis.record);
    }
    accepted.findings.extend(wiring);
    Ok(Some(accepted))
}

/// Attribute each proven physical short to an accepted contract covering every
/// joined domain. The witness and component counts remain the physical facts.
pub fn annotate_contract_shorts(
    summary: &mut fabric_analysis::check_summary::PartitionSummary,
    declared: &[fabric_model::disclosures::ContractDomains],
    accepted: &[ContractRecord],
) {
    use fabric_analysis::check_summary::PartitionSummary;
    use fabric_validate::domains::DomainDescriptors;

    let PartitionSummary::Shorts { shorts, .. } = summary else {
        return;
    };
    let descriptors = DomainDescriptors::default().with_accepted_isolation(
        declared
            .iter()
            .filter(|entry| {
                accepted
                    .iter()
                    .any(|record| record.contract == entry.contract)
            })
            .map(|entry| (entry.contract.clone(), entry.domains.clone())),
    );
    for short in shorts {
        let names: Vec<_> = short.domains.iter().map(|(name, _)| name.clone()).collect();
        short.accepted_by_plane_contract = descriptors
            .accepted_plane_contract(&names)
            .map(str::to_owned);
    }
}

/// A literal-only contract records no cuts. Existing losing bridges therefore
/// remain unjudged by the contract, as they do in the flat report.
pub(crate) fn annotate_literal_contract_bridges(
    summary: &mut fabric_analysis::check_summary::BridgeSummary,
    contracts: &[ContractRecord],
) {
    use fabric_analysis::check_summary::{BridgeContext, BridgeSummary};
    let BridgeSummary::Assessed(bridges) = summary else {
        return;
    };
    if contracts.is_empty() {
        return;
    }
    debug_assert!(contracts.iter().all(|contract| contract.cuts.is_empty()));
    bridges.hints = contracts
        .iter()
        .filter_map(ContractRecord::authoring_hint)
        .collect();
    bridges.unjudged = bridges.losing_total;
    let contract_names = contracts
        .iter()
        .map(|contract| contract.contract.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    if let Some(power) = &mut bridges.power {
        for bridge in &mut power.remaining_sample {
            bridge.context = BridgeContext::Unjudged {
                contract_names: contract_names.clone(),
            };
        }
    }
}

/// The outcome of one contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractAnalysis {
    pub contract: String,
    pub severity: IsolationSeverity,
    pub findings: Vec<IsolationFinding>,
    /// Endpoint-local cables and assemblies that more than one plane owns, exempt because the
    /// contract does not judge endpoint-local elements; empty when it does.
    pub endpoint_single_points: Vec<String>,
    /// What each plane owns after the closure rule, as `(element kind, element)`.
    pub plane_elements: BTreeMap<String, BTreeSet<(String, String)>>,
    /// The persisted verdict facts: cuts, counts and plane membership of switches.
    pub record: ContractRecord,
}

/// Derive planes from their domains: switches are labeled by the domain whose region reaches
/// them first, seeded by the switches the domain's terminals attach to; a cable or assembly
/// belongs to the plane whose region holds one of its links, and one that no region holds belongs
/// to every plane whose region one of its links touches.
fn derive_planes(
    topology: &Topology<'_>,
    derived: &[(&str, &str)],
) -> Result<BTreeMap<String, Members>> {
    let mut seeds = Vec::new();
    let mut terminal_planes = BTreeMap::<&str, Vec<&str>>::new();
    let mut domain_members = Vec::new();
    for (plane, domain) in derived {
        PLANE_DERIVATIONS.with(|count| count.set(count.get() + 1));
        let terminals = topology
            .domains
            .get(&crate::verilog_hops::named_domain_key(domain))
            .with_context(|| {
                format!("plane {plane}: domain {domain} has no admitted NIC membership")
            })?;
        let mut attached = BTreeSet::new();
        for terminal in terminals {
            ensure!(
                topology.compute_ports.contains_key(terminal),
                "plane {plane}: domain member {terminal} is not an endpoint terminal"
            );
            terminal_planes.entry(terminal).or_default().push(plane);
            for &link in topology
                .links_at_port
                .get(terminal.as_str())
                .into_iter()
                .flatten()
            {
                for switch in topology.switch_ends(link) {
                    attached.insert(switch.to_owned());
                }
            }
        }
        ensure!(
            !attached.is_empty(),
            "plane {plane}: domain {domain} reaches no switch"
        );
        seeds.push(((*plane).to_owned(), attached));
        domain_members.push(terminals);
    }
    let regions = region_labels(&seeds, topology.connections, &topology.switch_ports);
    let mut planes: BTreeMap<String, Members> = derived
        .iter()
        .map(|(plane, _)| ((*plane).to_owned(), Members::default()))
        .collect();
    for (switch, plane) in &regions.labels {
        Topology::claim_switch(switch, planes.get_mut(plane).expect("derived plane"));
    }
    for (switch, owners) in &regions.conflicts {
        for plane in owners {
            Topology::claim_switch(switch, planes.get_mut(plane).expect("derived plane"));
        }
    }
    let label_of = |port: &str| -> BTreeSet<&str> {
        let mut label = BTreeSet::new();
        if let Some(switch) = topology.switch_ports.get(port) {
            if let Some(plane) = regions.labels.get(switch) {
                label.insert(plane.as_str());
            } else if let Some(owners) = regions.conflicts.get(switch) {
                label.extend(owners.iter().map(String::as_str));
            }
        } else if let Some(owners) = terminal_planes.get(port) {
            label.extend(owners.iter().copied());
        }
        label
    };
    let link_labels: Vec<BTreeSet<&str>> = topology
        .connections
        .iter()
        .map(|link| {
            let mut label = label_of(&link.src_path);
            label.extend(label_of(&link.dst_path));
            label
        })
        .collect();
    for (segment, links) in &topology.links_of_segment {
        let inside: BTreeSet<&str> = links
            .iter()
            .filter(|&&link| link_labels[link].len() == 1)
            .flat_map(|&link| link_labels[link].iter().copied())
            .collect();
        let owners = if inside.is_empty() {
            links
                .iter()
                .flat_map(|&link| link_labels[link].iter().copied())
                .collect()
        } else {
            inside
        };
        for owner in owners {
            let members = planes.get_mut(owner).expect("derived plane");
            if topology.assemblies.contains_key(segment) {
                topology.claim_assembly(segment, members);
            } else {
                members
                    .elements
                    .insert((Kind::Cable, (*segment).to_owned()));
                members.links.extend(links);
            }
        }
    }
    Ok(planes)
}

/// Judge every declared contract against the built model. `closure` is `Claim` in production.
#[doc(hidden)]
pub fn analyze_contracts(
    components: &crate::verilog::BoundComponents,
    constraints: &ConstraintSet,
    fabric: &FabricDef,
    closure: ClosureRule,
) -> Result<Vec<ContractAnalysis>> {
    let planes = read_planes(constraints, &[])?;
    let contracts = read_contracts(constraints, &planes)?;
    if contracts.is_empty() {
        return Ok(Vec::new());
    }
    let topology = Topology::new(components, fabric);
    let mut analyses = Vec::new();
    for contract in &contracts {
        analyses.push(analyze(&topology, &planes, contract, closure)?);
    }
    Ok(analyses)
}

fn analyze(
    topology: &Topology<'_>,
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
    contract: &ContractSpec<'_>,
    closure: ClosureRule,
) -> Result<ContractAnalysis> {
    analyze_with_evidence(topology, planes, contract, closure, None)
}

fn analyze_with_evidence(
    topology: &Topology<'_>,
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
    contract: &ContractSpec<'_>,
    closure: ClosureRule,
    mut evidence: Option<&mut closed_owner::Evidence>,
) -> Result<ContractAnalysis> {
    let name = contract.name;
    let derived: Vec<(&str, &str)> = contract
        .planes
        .iter()
        .filter_map(|plane| planes[plane.as_str()].domain.map(|d| (plane.as_str(), d)))
        .collect();
    let mut members: BTreeMap<String, Members> = if derived.is_empty() {
        BTreeMap::new()
    } else {
        derive_planes(topology, &derived).with_context(|| format!("plane contract {name}"))?
    };
    for plane in &contract.planes {
        let entry = members.entry(plane.clone()).or_default();
        for element in &planes[plane.as_str()].elements {
            topology
                .resolve(element, entry)
                .with_context(|| format!("plane {plane} of contract {name}"))?;
        }
    }
    let mut allowed = Members::default();
    for element in &contract.allow {
        topology
            .resolve(element, &mut allowed)
            .with_context(|| format!("RT_CONTRACT_ALLOW_SHARED of contract {name}"))?;
    }
    // Native switches: what each plane owns before any link pulls a far end in.
    let native: BTreeMap<&str, BTreeSet<&str>> = members
        .iter()
        .map(|(plane, set)| {
            (
                plane.as_str(),
                set.elements
                    .iter()
                    .filter(|(kind, _)| *kind == Kind::Switch)
                    .map(|(_, path)| path.as_str())
                    .collect(),
            )
        })
        .collect();
    if let Some(evidence) = evidence.as_deref_mut().filter(|e| e.capture_branch) {
        for (plane, name) in contract.planes.iter().enumerate() {
            for (kind, switch) in &members[name].elements {
                if *kind == Kind::Crossbar {
                    evidence
                        .native_crossbars
                        .entry(switch.clone())
                        .or_default()
                        .insert(plane);
                }
            }
            for switch in &native[name.as_str()] {
                evidence
                    .native_switches
                    .entry((*switch).to_owned())
                    .or_default()
                    .insert(plane);
            }
        }
    }
    let mut pulled = BTreeMap::<String, BTreeMap<Element, BTreeSet<usize>>>::new();
    let mut closed = members.clone();
    for (plane, set) in closed.iter_mut() {
        pulled.insert(plane.clone(), close_over_links(topology, set, closure));
    }
    let mut findings = Vec::new();
    let reported = shared_elements(
        &closed,
        &allowed,
        contract,
        |a, b| topology.covers(a, b),
        &topology.lanes,
    );
    // An endpoint-local cable or assembly is the endpoint's own fate: listed, not judged, unless
    // the contract claims endpoint-level redundancy.
    let (local, reported): (Vec<_>, Vec<_>) = reported.into_iter().partition(|(element, _)| {
        !contract.judge_endpoint_local && topology.endpoint_local(element)
    });
    let endpoint_single_points: Vec<String> = local
        .iter()
        .map(|(element, _)| format!("{} {}", element.0.name(), element.1))
        .collect();
    for (element, element_planes) in reported {
        let via: BTreeSet<usize> = element_planes
            .iter()
            .filter_map(|plane| pulled.get(*plane).and_then(|p| p.get(element)))
            .flatten()
            .copied()
            .collect();
        let parent = (element.0 == Kind::Lane)
            .then(|| {
                topology
                    .lane_assembly
                    .get(&element.1)
                    .map(|a| (*a).to_owned())
            })
            .flatten();
        if let Some(evidence) = evidence.as_deref_mut() {
            evidence.shared.push(closed_owner::Shared {
                element: element.clone(),
                planes: element_planes.iter().map(|&name| name.to_owned()).collect(),
                parent: parent.clone(),
                via: via
                    .iter()
                    .map(|&link| {
                        let edge = &topology.connections[link];
                        [edge.src_path.clone(), edge.dst_path.clone()]
                    })
                    .collect(),
            });
        }
        let via = via
            .into_iter()
            .map(|link| topology.link_name(link))
            .collect();
        findings.push(shared_finding(
            contract,
            element,
            element_planes,
            parent,
            via,
        ));
    }

    // Crossing links: a link a plane claims whose far end the closure rule pulled in, and that
    // switch is native to another plane. One finding per link and pair of planes, naming every
    // such end.
    let mut crossings = BTreeMap::<(usize, String, String), BTreeSet<(String, String)>>::new();
    for (plane, pulled_in) in &pulled {
        for ((kind, switch), links) in pulled_in {
            if *kind != Kind::Switch {
                continue;
            }
            for (other, switches) in &native {
                if *other == plane.as_str() || !switches.contains(switch.as_str()) {
                    continue;
                }
                let (first, second) = if plane.as_str() < *other {
                    (plane.as_str(), *other)
                } else {
                    (*other, plane.as_str())
                };
                for &link in links {
                    crossings
                        .entry((link, first.to_owned(), second.to_owned()))
                        .or_default()
                        .insert((switch.clone(), (*other).to_owned()));
                }
            }
        }
    }
    for ((link, first, second), ends) in crossings {
        let connection = &topology.connections[link];
        let crossing = closed_owner::Crossing {
            planes: [first, second],
            ports: [connection.src_path.clone(), connection.dst_path.clone()],
            assembly: connection.segment_cable_ids.clone(),
            landing: ends.into_iter().collect(),
        };
        if let Some(evidence) = evidence.as_deref_mut() {
            evidence.crossing.push(crossing.clone());
        }
        findings.push(crossing.finding(contract));
    }
    let plane_elements = closed
        .iter()
        .map(|(plane, set)| {
            (
                plane.clone(),
                set.elements
                    .iter()
                    .map(|(kind, id)| (kind.name().to_owned(), id.clone()))
                    .collect(),
            )
        })
        .collect();
    let (record, plane_endpoints) = judge_connectivity(
        topology,
        contract,
        &closed,
        &allowed,
        &mut findings,
        evidence.as_deref_mut(),
    )
    .with_context(|| format!("plane contract {name}"))?;
    // A shared element names a sample pair: the two first endpoints, by path, that the planes
    // sharing it serve, so the reader has two concrete endpoints it can carry traffic between.
    for found in findings
        .iter_mut()
        .filter(|f| f.kind == IsolationFindingKind::SharedElement)
    {
        let served: BTreeSet<&String> = found
            .planes
            .iter()
            .filter_map(|plane| contract.planes.iter().position(|p| p == plane))
            .flat_map(|index| plane_endpoints[index].iter())
            .collect();
        let mut pair = served.into_iter();
        if let (Some(a), Some(b)) = (pair.next(), pair.next()) {
            found
                .message
                .push_str(&format!("; sample pair {a} <-> {b}"));
            found.sample_pair = vec![a.clone(), b.clone()];
        }
    }
    if let Some(evidence) = evidence {
        if evidence.capture_branch {
            evidence.scalar_links = topology
                .connections
                .iter()
                .filter_map(|route| {
                    let [cable] = route.segment_cable_ids.as_slice() else {
                        return None;
                    };
                    Some((
                        [route.src_path.clone(), route.dst_path.clone()],
                        cable.clone(),
                    ))
                })
                .collect();
        }
        evidence.plane_endpoints = plane_endpoints;
        if let Some(valid) = &mut evidence.direct_scalar_routes {
            let mut cable_units = BTreeSet::new();
            let mut endpoints = BTreeSet::new();
            *valid = topology.assemblies.is_empty()
                && topology.connections.iter().all(|route| {
                    let [cable] = route.segment_cable_ids.as_slice() else {
                        return false;
                    };
                    cable_units.insert(cable)
                        && (evidence.capture_branch
                            || [&route.src_path, &route.dst_path].into_iter().all(|port| {
                                topology
                                    .compute_ports
                                    .get(port)
                                    .is_none_or(|owner| endpoints.insert(owner))
                            }))
                });
        }
        // The placed analyzer puts endpoints without a switch in one empty
        // signature class across the whole contract. Only switch-anchored
        // routes make all judged signatures local to this owner.
        evidence.switch_anchored_routes = topology.connections.iter().all(|link| {
            !link.segment_cable_ids.is_empty()
                && (topology.switch_ports.contains_key(&link.src_path)
                    || topology.switch_ports.contains_key(&link.dst_path))
        });
    }
    Ok(ContractAnalysis {
        contract: name.to_owned(),
        severity: contract.severity,
        findings,
        endpoint_single_points,
        plane_elements,
        record,
    })
}

fn shared_finding(
    contract: &ContractSpec<'_>,
    element: &Element,
    planes: Vec<&str>,
    parent: Option<String>,
    via: Vec<String>,
) -> IsolationFinding {
    let mut message = format!(
        "shared_element: {} {} is in planes {}",
        element.0.name(),
        element.1,
        planes.join(", ")
    );
    if let Some(parent) = &parent {
        message.push_str(&format!(" (lane of assembly {parent})"));
    }
    if !via.is_empty() {
        message.push_str(&format!(" (via {})", capped(&via, 3)));
    }
    let mut found = IsolationFinding::new(
        contract.name,
        contract.severity,
        IsolationFindingKind::SharedElement,
        planes.into_iter().map(str::to_owned).collect(),
        message,
    );
    found.element = Some(element.1.clone());
    found.element_kind = Some(element.0.name().to_owned());
    found.parent = parent;
    found.via = via;
    found
}

fn plane_switches(
    contract: &ContractSpec<'_>,
    closed: &BTreeMap<String, Members>,
) -> BTreeMap<String, Vec<u32>> {
    closed
        .iter()
        .flat_map(|(plane, set)| {
            let index = contract.planes.iter().position(|p| p == plane).unwrap_or(0) as u32;
            set.elements
                .iter()
                .filter(|(kind, _)| *kind == Kind::Switch)
                .map(move |(_, path)| (path.clone(), index))
        })
        .fold(
            BTreeMap::<String, Vec<u32>>::new(),
            |mut map, (path, index)| {
                map.entry(path).or_default().push(index);
                map
            },
        )
}

/// Slice B: per-plane connectivity (4.2) and single-element failures (4.3) of one contract. Pushes
/// `pair_below_min` and `single_failure` findings and returns the contract's verdict facts.
fn judge_connectivity(
    topology: &Topology<'_>,
    contract: &ContractSpec<'_>,
    closed: &BTreeMap<String, Members>,
    allowed: &Members,
    findings: &mut Vec<IsolationFinding>,
    evidence: Option<&mut closed_owner::Evidence>,
) -> Result<(ContractRecord, Vec<BTreeSet<String>>)> {
    use crate::verilog_plane_resilience as resilience;
    let (mut thresholds, branch) = match evidence {
        Some(e) => (
            Some(&mut e.thresholds),
            e.capture_branch.then_some(&mut e.branch),
        ),
        None => (None, None),
    };
    let name = contract.name;
    // Dense ids: endpoints and switches by path, link elements by (kind, id).
    let endpoint_paths: Vec<String> = topology
        .compute_ports
        .values()
        .chain(&topology.explicit_endpoints)
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let endpoint_id: BTreeMap<&str, u32> = endpoint_paths
        .iter()
        .enumerate()
        .map(|(i, path)| (path.as_str(), i as u32))
        .collect();
    let switch_paths: Vec<String> = topology
        .switch_ports
        .values()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let switch_id: BTreeMap<&str, u32> = switch_paths
        .iter()
        .enumerate()
        .map(|(i, path)| (path.as_str(), i as u32))
        .collect();
    let mut lane_of_link = BTreeMap::<usize, &str>::new();
    for lanes in topology.lanes.values() {
        for (port, link) in lanes {
            if let Some(link) = link {
                lane_of_link.insert(*link, port.as_str());
            }
        }
    }
    let mut element_ids = BTreeMap::<Element, u32>::new();
    let mut element_list = Vec::<Element>::new();
    let mut first_route_phase = thresholds.is_some().then(Vec::new);
    let mut element = |kind: Kind, id: &str, route: &ConnectionDef| -> u32 {
        *element_ids.entry((kind, id.to_owned())).or_insert_with(|| {
            element_list.push((kind, id.to_owned()));
            if let Some(phases) = &mut first_route_phase {
                phases.push(RoutePhase::of(&route.segment_cable_ids));
            }
            (element_list.len() - 1) as u32
        })
    };
    let end = |port: &str| -> Option<resilience::End> {
        topology
            .switch_ports
            .get(port)
            .map(|switch| resilience::End::Switch(switch_id[switch.as_str()]))
            .or_else(|| {
                topology
                    .compute_ports
                    .get(port)
                    .map(|compute| resilience::End::Endpoint(endpoint_id[compute.as_str()]))
            })
    };
    let mut planes = Vec::new();
    let mut plane_names = Vec::new();
    for plane in &contract.planes {
        plane_names.push(plane.clone());
        let mut links = Vec::new();
        for &index in &closed[plane].links {
            let connection = &topology.connections[index];
            let (Some(a), Some(b)) = (end(&connection.src_path), end(&connection.dst_path)) else {
                continue;
            };
            let mut elements: Vec<u32> = connection
                .segment_cable_ids
                .iter()
                .map(|segment| {
                    let kind = if topology.assemblies.contains_key(segment.as_str()) {
                        Kind::Assembly
                    } else {
                        Kind::Cable
                    };
                    element(kind, segment, connection)
                })
                .collect();
            if let Some(port) = lane_of_link.get(&index) {
                elements.push(element(Kind::Lane, port, connection));
            }
            links.push(resilience::Link { a, b, elements });
        }
        planes.push(links);
    }
    // Judged endpoints: the authored ones, or every endpoint some plane serves.
    let mut judged = vec![false; endpoint_paths.len()];
    if contract.endpoints.is_empty() {
        for links in &planes {
            for link in links {
                for end in [link.a, link.b] {
                    if let resilience::End::Endpoint(e) = end {
                        judged[e as usize] = true;
                    }
                }
            }
        }
    } else {
        for typed in &contract.endpoints {
            let path = typed
                .strip_prefix("cell:")
                .with_context(|| format!("malformed endpoint reference {typed:?}"))?;
            let prefix = format!("{path}/");
            let mut any = false;
            for (i, endpoint) in endpoint_paths.iter().enumerate() {
                if endpoint == path || endpoint.starts_with(&prefix) {
                    judged[i] = true;
                    any = true;
                }
            }
            ensure!(any, "RT_CONTRACT_ENDPOINTS {path} names no endpoint");
        }
    }
    // The endpoints each plane serves, for the sample pair of a shared element.
    let plane_endpoints: Vec<BTreeSet<String>> = planes
        .iter()
        .map(|links| {
            links
                .iter()
                .flat_map(|link| [link.a, link.b])
                .filter_map(|end| match end {
                    resilience::End::Endpoint(e) => Some(endpoint_paths[e as usize].clone()),
                    _ => None,
                })
                .collect()
        })
        .collect();
    let net = resilience::Net {
        switches: switch_paths.len(),
        endpoints: endpoint_paths.len(),
        elements: element_list.len(),
        judged,
        planes,
    };
    if let Some(output) = branch {
        *output = open_owner::parent_branch(
            &net,
            &endpoint_paths,
            &switch_paths,
            &element_list,
            |element| {
                allowed
                    .elements
                    .iter()
                    .any(|permit| topology.covers(permit, element))
            },
        );
    }
    let params = resilience::Params {
        min_planes: contract.min_planes.unwrap_or(1),
        force_recompute: false,
        broken_bridge_count: false,
    };
    let analyzer = resilience::Analyzer::new(&net, params);
    if let Some(rows) = thresholds
        .as_deref_mut()
        .and_then(|e| e.leading_components.as_mut())
    {
        for (component, endpoint) in analyzer.leading_components() {
            if let Some(switch) = component {
                rows.push((
                    switch_paths[switch as usize].clone(),
                    endpoint_paths[endpoint as usize].clone(),
                ));
            }
        }
    }
    let result = analyzer.run_with_attachment_folds(matches!(
        topology.components.as_ref(),
        Some(ComponentKinds::Placed(_))
    ));
    let endpoint_name = |e: u32| endpoint_paths[e as usize].clone();
    let plane_name = |p: usize| plane_names[p].clone();
    if let Some(k) = contract.min_planes {
        for group in &result.below_min {
            let row = BelowMinimum {
                connected: group.connected,
                pairs: group.pairs,
                sample: [endpoint_name(group.sample.0), endpoint_name(group.sample.1)],
            };
            if let Some(thresholds) = thresholds.as_deref_mut() {
                thresholds.below.push(row.clone());
            }
            findings.push(row.finding(contract, k));
        }
    }
    let describe = |cut: &resilience::Cut| -> (Kind, String) {
        match cut.failing {
            resilience::Failing::Switch(s) => (Kind::Switch, switch_paths[s as usize].clone()),
            resilience::Failing::Element(x) => element_list[x as usize].clone(),
        }
    };
    let mut cuts = Vec::new();
    let mut local_cuts = 0u64;
    for cut in &result.cuts {
        let (kind, id) = describe(cut);
        if cut.local {
            local_cuts += 1;
        }
        // An endpoint-local cable or assembly is recorded too, unless it is the endpoint's own
        // attachment (all its links end on that endpoint): a link inside the fabric that only one
        // host depends on, such as the internal link of a switch half that carries the management
        // host, is judged like any other cut. Endpoint-local switches and lanes stay counted only
        // (the simulate commands judge them from the contract's plane counts).
        let own_fate = cut.local
            && (!matches!(kind, Kind::Cable | Kind::Assembly)
                || topology.endpoint_local(&(kind, id.clone())));
        if !own_fate {
            cuts.push(ElementCut {
                element_kind: kind.name().to_owned(),
                element: id.clone(),
                planes: cut.planes.iter().map(|&p| plane_name(p)).collect(),
                pairs_affected: cut.pairs_affected,
                pairs_below_min: cut.pairs_below_min,
                max_lost: cut.max_lost,
                local: cut.local,
            });
        }
        // Single-failure judgement: enumerated kinds only; elements the contract allows and
        // endpoint-local ones (unless the contract claims endpoint redundancy) are exempt.
        let reported_kind = match kind {
            Kind::Switch if contract.failure_kinds.contains(&Kind::Switch) => Some(Kind::Switch),
            Kind::Switch if contract.failure_kinds.contains(&Kind::Crossbar) => {
                Some(Kind::Crossbar)
            }
            Kind::Switch => None,
            other => contract.failure_kinds.contains(&other).then_some(other),
        };
        let Some(reported_kind) = reported_kind else {
            continue;
        };
        if (cut.local && !contract.judge_endpoint_local)
            || allowed
                .elements
                .iter()
                .any(|allow| topology.covers(allow, &(kind, id.clone())))
        {
            continue;
        }
        let over_m = contract.max_planes_lost.is_some_and(|m| cut.max_lost > m);
        let below_k = contract.min_planes.is_some() && cut.pairs_below_min > 0;
        if !over_m && !below_k {
            continue;
        }
        let affected = if over_m {
            cut.pairs_by_lost
                .iter()
                .filter(|(lost, _)| **lost > contract.max_planes_lost.unwrap_or(0))
                .map(|(_, pairs)| pairs)
                .sum::<u64>()
                .max(cut.pairs_below_min)
        } else {
            cut.pairs_below_min
        };
        let row = Failure {
            order: match cut.failing {
                resilience::Failing::Switch(_) => FailureOrder::Switch,
                resilience::Failing::Element(index) => FailureOrder::Element {
                    first_plane: cut.planes[0],
                    phase: first_route_phase
                        .as_ref()
                        .map_or(RoutePhase::Direct, |phases| phases[index as usize]),
                },
            },
            kind: reported_kind,
            name: id,
            planes: cut.planes.iter().map(|&p| plane_name(p)).collect(),
            lost: cut.planes_lost.iter().map(|&p| plane_name(p)).collect(),
            remaining: cut.remaining.iter().map(|&p| plane_name(p)).collect(),
            sample: [endpoint_name(cut.sample.0), endpoint_name(cut.sample.1)],
            affected,
            over_max: over_m,
            below_min: below_k,
        };
        if let Some(thresholds) = thresholds.as_deref_mut() {
            thresholds.failures.push(row.clone());
        }
        findings.push(row.finding(contract));
    }
    cuts.sort_by(|a, b| (&a.element_kind, &a.element).cmp(&(&b.element_kind, &b.element)));
    let plane_switches = plane_switches(contract, closed);
    let record = ContractRecord {
        contract: name.to_owned(),
        planes: plane_names,
        min_planes: contract.min_planes,
        max_planes_lost: contract.max_planes_lost,
        endpoints: result.judged_endpoints,
        pairs: result.pairs,
        classes: result.classes as u64,
        min_connected: result.min_connected,
        endpoint_local_cuts: local_cuts,
        recomputed_elements: result.recomputes as u64,
        cuts,
        plane_switches,
    };
    Ok((record, plane_endpoints))
}

/// Up to `limit` items, then "and N more".
fn capped(items: &[String], limit: usize) -> String {
    let mut text = items[..items.len().min(limit)].join(", ");
    if items.len() > limit {
        text.push_str(&format!(" and {} more", items.len() - limit));
    }
    text
}

fn accept_contract(
    findings: Vec<IsolationFinding>,
    contract: &ContractSpec<'_>,
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
    constraints: &ConstraintSet,
    accepted: &mut Vec<IsolationFinding>,
) -> Result<()> {
    if findings.is_empty() {
        return Ok(());
    }
    match contract.severity {
        IsolationSeverity::Error => {
            let message = format!(
                "plane contract {}: {}",
                contract.name,
                findings
                    .iter()
                    .map(|f| f.message.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
            );
            let plane_clauses = contract
                .planes
                .iter()
                .flat_map(|plane| planes[plane.as_str()].clauses.iter().copied());
            Err(
                crate::verilog_constraints::ConstraintRejection::new(message)
                    .with_obligations(
                        contract.clauses.iter().copied().chain(plane_clauses),
                        constraints,
                    )
                    .into(),
            )
        }
        IsolationSeverity::Warning => {
            accepted.extend(findings);
            Ok(())
        }
    }
}

/// Switches labeled by the plane whose region reaches them first, seeded by each plane's
/// attached switches and grown level by level; a switch first reached from several planes on
/// one level takes the one with the most links into it (ties by name). Switches seeded by several
/// planes are conflicts and stay unlabeled.
struct RegionLabels {
    labels: BTreeMap<String, String>,
    conflicts: BTreeMap<String, BTreeSet<String>>,
}

fn region_labels(
    planes: &[(String, BTreeSet<String>)],
    connections: &[ConnectionDef],
    switch_ports: &BTreeMap<String, String>,
) -> RegionLabels {
    let mut owners = BTreeMap::<String, BTreeSet<String>>::new();
    for (plane, seeds) in planes {
        for switch in seeds {
            owners
                .entry(switch.clone())
                .or_default()
                .insert(plane.clone());
        }
    }
    let mut labels = BTreeMap::new();
    let mut conflicts = BTreeMap::new();
    for (switch, planes) in owners {
        if planes.len() == 1 {
            labels.insert(switch, planes.into_iter().next().unwrap_or_default());
        } else {
            conflicts.insert(switch, planes);
        }
    }
    let mut neighbors = BTreeMap::<&str, Vec<&str>>::new();
    for link in connections {
        if let (Some(a), Some(b)) = (
            switch_ports.get(&link.src_path),
            switch_ports.get(&link.dst_path),
        ) {
            neighbors.entry(a).or_default().push(b);
            neighbors.entry(b).or_default().push(a);
        }
    }
    let mut frontier: BTreeSet<String> = labels.keys().cloned().collect();
    while !frontier.is_empty() {
        let mut votes = BTreeMap::<String, BTreeMap<String, usize>>::new();
        for switch in &frontier {
            let label = labels[switch].clone();
            for next in neighbors.get(switch.as_str()).into_iter().flatten() {
                if !labels.contains_key(*next) && !conflicts.contains_key(*next) {
                    *votes
                        .entry((*next).to_owned())
                        .or_default()
                        .entry(label.clone())
                        .or_default() += 1;
                }
            }
        }
        frontier = BTreeSet::new();
        for (switch, tally) in votes {
            let best = tally
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(label, _)| label.clone())
                .unwrap_or_default();
            labels.insert(switch.clone(), best);
            frontier.insert(switch);
        }
    }
    RegionLabels { labels, conflicts }
}
