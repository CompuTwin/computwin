//! The trust root's obligations and the model invariants, composed over the term model
//! (RT-ARCH-814 step 7h).
//!
//! A design too large to expand has no `FabricDef`, yet the flat build checks the one it makes
//! before it seals it: `fabric_trust::validate_fabricdef_root` (14 obligations), the invariants of
//! `fabric_verify::check_all_fabricdef_invariants`, and the rows `verify.CableLengthFeasibility`,
//! `verify.RackPlacementCoverage` and the conductor checks. This module is each of them as a
//! function of the term model, with the flat words. Nothing here wires it into a build (step 7w).
//!
//! # Entry functions and their order
//!
//! * [`root_obligations`]: the 14 obligations in the flat order, then the first failure is the
//!   error ("Build FabricDef root validation failed: ...").
//! * [`invariants`]: the 13 groups of `check_all_fabricdef_invariants` in the flat order (E1, E2,
//!   E3, E4, E6, E7, E8, MK0 to MK6 as one group, R1 to R5); the error is the first violation,
//!   `[<invariant>] <message>`.
//! * [`cable_reach_counts`], [`placement_counts`], [`conductor_rows`]: what the three diagnostic
//!   rows read. The flat order of the build is: root obligations, the persisted-model checks, the
//!   invariants and the rows (`build_verilog_graph`, `run_design_checks_with_graph`).
//!
//! # Mechanisms
//!
//! * **unit**: the model of the chain of placements down to one block type at its first
//!   placement, expanded by [`crate::normalize::expand`] into a small `FabricDef`; the flat
//!   function runs on it unchanged (`fabric_model::check_words`), once per type, in the order of
//!   the first placements. A type's verdict holds at each of its placements (the rows of a term
//!   are the same at each, a variant is a term of its own). A unit holds the rows of a chain, not
//!   the routes (they are derived), so only checks that read rows run on it. The scope role and
//!   the leaf-row ordinal of a node are rows of the placement of the node, one term below the
//!   term that holds it: a unit reads them from there for each node of its chain. A chain that
//!   adds no hierarchy or scope rows reuses the root unit's checked hierarchy.
//! * **fold**: counts by formula from the rows (`CableTypes`, `Cables`, `Computes`, hierarchy and
//!   placement rows) times placements, and `paths::closed_flat` (one entry per closed link class).
//! * **class (a)**: holds by construction. The row records the proof and the control: the field
//!   the flat check reads, tampered in `expand_full` of a small design, fails the flat check
//!   (`tests/root_checks.rs`, `the_class_a_*_are_not_vacuous`).
//! * **Outcome::Refused**: not composed, named. Obligations 1 and 11 and invariant E8 are decided
//!   by `build::whole_model_checks` (`WholeModel`): the ladder runs them first and passes
//!   `decided = true`, so nothing is checked twice; a stand-alone call runs them itself.
//!
//! # The table (Step 1 of the brief; "differs" is where the body disagrees with the design)
//!
//! Obligations (`root_semantics::check`, then `check_fabricdef_obligations`):
//!
//! | # | Obligation | Reads | Design | Here | Authorable fault, or why none |
//! |---|---|---|---|---|---|
//! | 1 | reachability-domains | declared domains | (b) 5c-2 | composed | `whole_model_checks::required_domains` (the `Domains` fact): passed, or the flat words under `invalid native reachability domains` |
//! | 2 | binary-cable-position-maps | cable `position_map` | (d)/(e) R-1 | `NotApplicable`, or refused R-1 (step 10) | none: a map is validated when the specification loads (`fabric-design` `specification.rs`: "binary position map requires schema 1, an ordinary two-ended fully populated MPO8 fiber cable ...") |
//! | 3 | nvlink-ownership | NVLink ports, owners | (b) M-type + M-cov | **differs: (a)** | `fabric.nvlink_projection()` runs per owner in `internal::term_rows` (`lowered.projection.map_err(..)?`) and in `lower_with_budget`: a model that exists passed it. A unit cannot run it (a rack's links name its trays' ports: "logical internal link references unknown boundary port"). Fault `switch_tier` `nvlink` on a switch: "switch NVLink terminals require explicit NVLink switch role without Ethernet mixing at <switch>" (earlier). Control: `tier = "nvlink"` on a switch row. |
//! | 4 | source-origins | `source_origins` | (a) | (a) confirmed | `verilog_origins::lower` lists the devices and cables of the fabric itself; `location()` numbers documents and locations, so `validate()` holds. No fault. Control: an origin of a device the fabric lacks. |
//! | 5 | unique-identities | every identity | (a) + per-term check | unit: `validate_runtime_fabric_identities` | none: the front end rejects two cells of one name; a connector id is `<cable path>/<end>`, the end names being distinct lane groups or the two terminals. Words carry the index of the record in the model (`switches[1]`), which a unit has as its own: the identity named is the same, the position is not (it needs a global ordinal; no authorable fault, so it never shows). Row-tamper parity and a control. |
//! | 6 | explicit-port-banks | port banks | (b) M-type | unit: `explicit_port_banks` | none: `ports` and `num_ports` come from one function (`port_banks`). Row-tamper parity: a switch row with `num_ports` 5 and 4 ports. |
//! | 7 | connection-endpoints | connections, ports | (a) | (a) confirmed | the ends are `resolved.port`, the outer terminal of a lane (a device port, or a terminal listed in `terminal_ends`/`fabric_terminals`). Tried: both ends of a patch on one net: "duplicate physical port use at <port>" (earlier). Controls: a connection to itself, one to an undeclared port. |
//! | 8 | mated-connector-pairs | connectors | (b) M-link | **differs: (a)** | `expand_plain` writes two connectors per plain cable, mate key = the cable path, medium = the type's. A cable of three lane groups (the only way to a group of 3): "unsupported lane group lowering at <cable>; a lane cable has exactly two equal whole-face ends" (earlier). Controls: one connector alone, two media. |
//! | 9 | device-geometry | `device_geometry` | (b) M-type + M-frame | **differs: (d)** | no producer writes `device_geometry` for a native design (grep `verilog*.rs`, `build/`); the check runs on units if a row exists. Control: an invalid record. |
//! | 10 | physical-row-topology-scope | `RT_ROW`, scopes | (b) M-row | unit: `physical_row_topology_scope` | none: `rack.row` is `projected.rows` of the lowering, which rejects "RT_ROW differs from nearest typed Row ancestor", "RT_ROW scope must be a strict typed ancestor of the rack", "rack row differs from authored RT_ROW", "RT_ROW requires an ordinary HDL scope or specified Row"; nested Rows: "facility scope .. has incompatible parent". Staged fault on the 200MW: a tamper of a rack row of the model, against the flat function on the same tamper. |
//! | 11 | cable-lengths | lengths | (b) 5c-1 | composed | `whole_model_checks::cable_lengths` over the cable rows (no placement is listed): passed or the obligation's words |
//! | 12 | connector-catalog | catalog | (b) M-fact | `checked_connector_catalog` of the root fact `authored_connectors` | none: both catalogs come from `registry.authored_connectors()`. Control: an authored connector the catalog lacks. |
//! | 13 | binary maps, second run | | (d)/(e) | as 2 | as 2 |
//! | 14 | cable-assemblies | assemblies | (b) M-row | placement contexts | Validate the distinct placed harness contexts, or reuse the assembly step in the production ladder. |
//!
//! Invariants (`FabricDefInvariantCheck::ALL`):
//!
//! | Group | Design | Here | Authorable fault, or why none |
//! |---|---|---|---|
//! | E1 PortAllocationUnique | (a) | (a) | none: "duplicate physical port use at <port>" (the lowering). Control: two connections from one port. |
//! | E2 NicCoverage | (b) M-cov | **fold, count only** | an optional (`required: false`) NIC with no cable: `[E2:NicCoverage] 1 compute NICs not in any connection: ["lonely/nic0"]`. The count is composed (NIC ports of the compute rows less the compute ends of `closed_flat`). The names are not: they need the placement of a type that has a NIC with no cable end, which no fact keeps (`Reach` drops the ranges that close; `TermStats` counts only the required ones). The flat sample is itself in hash order, so only the count and the set are the words. **Finding: needs a new fact** (per term, the unconnected NIC leaves as a chain and a pin). |
//! | E3 ConnectorIdUnique | (a) | (a) | none (see 5). Control: two connectors with one id. |
//! | E4 PanelPortConservation | (b) M-row | units: `panel_port_conservation_of_panels` | none: both faces come from one `positions`. The panel-face loop of E4 reads connector ids, which are `Opaque` in a native model: vacuous. Row-tamper parity: `back_positions` of a panel row. |
//! | E6 MediumPreservation | (a) | (a) | vacuous: it joins connectors to connections by `mate_key`, and a native connection has none (`lane_connections`). Control: a connection that carries one. |
//! | E7 NonEmptyOutput | (b) | fold | an `external network` (a switch) and no cable: `[E7:NonEmptyOutput] expansion produced zero connections`. |
//! | E8 CableLengthPositive | (b) 5c-1 | composed | the same `cable_lengths` verdict, a violated row when it fails |
//! | MK0 | (b) | fold | a top cell named `\NMS-1`: `[MK0:NoSentinelCables] connector 'NMS-1/HALL/ROW_0/DST_RACK/patch0/a' has no-match sentinel mate_key 'NMS-1/HALL/ROW_0/DST_RACK/patch0'`. The key is the cable path and is split at its first `-`, so only a first segment `NMS-`, `NMD-`, `NME-` can match; the connector is the first cable in path order, its first end. |
//! | MK1 to MK4, MK6 | (b) | (a) | none: a cable's two connectors have one key (its path, not empty), one catalogued type (`check_cable_head`) and one medium; a native connection has no key. Controls: each tampered. |
//! | MK5 | (b) | (a) | **unreachable**: MK1 returns first for any group that is not two. |
//! | R1, R2 | (b) M-link | (a) | none: the length of a composed connection is the sum of its steps (`compose_paths`); a direct one is its cable's. Controls: a connector length (R1), a connection length on `direct` (R2). |
//! | R3, R4 | (b) M-row | (a) | vacuous for a native model: both read panel-face connector ids. Controls with an invented panel-face connector. |
//! | R5 | (a) | (a) | none (see MK). Control: a key held by one connector. |
//!
//! The diagnostic rows: `cable_reach_counts` counts `connectors` (two per plain cable placement),
//! strand assemblies (a harness template with no member), `located_racks` (a rack row with an
//! envelope and a position, an orientation (the flat index refuses the whole fabric) or a frame
//! that covers it, found by a walk that carries the frames below) and `first_cable`, the least
//! cable path in natural mate-key order (a plain cable's key is its path), named only within
//! the diagnostic budget of 100,000 cables.
//! `placement_counts` counts the device nodes with no device ancestor and those covered by a
//! rack placement or an absence at them or an ancestor; a placement row is keyed in the term of
//! the rack, so the paths an ancestor covers are carried down. `conductor_rows` is true when
//! the model has a power part or a cable end whose face spells a connector other than the cable's
//! (an `end_faces` row, MK7).
//!
//! # Overlap with 7e
//!
//! The unit of this
//! module is written to read rows only and was written before `build/unit.rs` (7e) was on main;
//! 7e's unit also holds the routes of the placement and is the one to use when a check needs them.
use super::context_index::ContextIndex;
use super::outcome::Outcome;
use super::parts::{bound_of, Bound};
use super::routes::CableTypeRow;
use super::{BuildCx, LocalCell};
use anyhow::{anyhow, bail, Context, Result};
use fabric_model::check_words;
use fabric_model::normalized::{
    self, ContextOverride, Model, Placement, PlacementOverride, RowKey, Table, Term, TermKey, REL,
};
use fabric_model::schema::NodeKind;
use fabric_model::FabricDef;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::{ops::Range, sync::Arc};

/// The 14 obligations of `validate_fabricdef_root`, in the flat order, with what each decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootReport {
    pub obligations: Vec<(&'static str, Outcome)>,
}

/// The diagnostic budget of `verify.CableLengthFeasibility` (`MAX_ASSESSED_CABLES`).
const MAX_ASSESSED_CABLES: u128 = 100_000;

/// What `verify.CableLengthFeasibility` reads of the model, counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CableReachCounts {
    /// `fabric.connectors.len()`: two per plain cable placement.
    pub connectors: u128,
    /// Strand-form assemblies: those with no member.
    pub assemblies_without_members: u128,
    /// Rack placements that have an envelope and a position (or an orientation, which makes the
    /// flat reach index refuse the whole fabric).
    pub located_racks: u128,
    /// The least cable in the order the flat check walks (mate key order, the cable's path),
    /// named only when the estimate is within the diagnostic budget: over it the flat check says
    /// no cable.
    pub first_cable: Option<String>,
}

/// What `verify.RackPlacementCoverage` counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementCounts {
    pub top_level_devices: u128,
    pub placed: u128,
}

// ---------------------------------------------------------------------------------------------
// Rows

fn any_row(model: &Model, table: Table) -> bool {
    model.rows.keys().any(|k| k.table == table)
}

/// The cable type rows of the model, by the term of the cable type.
pub(super) fn cable_types(model: &Model) -> Result<BTreeMap<TermKey, Arc<CableTypeRow>>> {
    let mut out = BTreeMap::new();
    for (key, value) in &model.rows {
        if key.table == Table::CableTypes {
            let row: CableTypeRow =
                serde_json::from_value(value.clone()).context("a CableTypes row")?;
            out.insert(key.term, Arc::new(row));
        }
    }
    Ok(out)
}

pub(super) type CableCells = BTreeMap<TermKey, Vec<(LocalCell, Arc<CableTypeRow>)>>;

/// The cable cells of each base term: (cell, the type row of the cable).
pub(super) fn cable_cells(
    cx: &BuildCx<'_>,
    model: &Model,
    types: &BTreeMap<TermKey, Arc<CableTypeRow>>,
) -> Result<CableCells> {
    let ids = cx.ids();
    let mut out: CableCells = BTreeMap::new();
    for term in ids.keys() {
        for (_, value) in model.rows_of(term, Table::Cables) {
            let cell = value
                .get("cell")
                .and_then(Value::as_u64)
                .context("a Cables row names its cell")? as u32;
            let local = LocalCell(cell);
            let ty = types.get(&ids.child(term, local)).with_context(|| {
                format!("cable cell {cell} of {} has no type row", ids.name(term))
            })?;
            out.entry(term).or_default().push((local, Arc::clone(ty)));
        }
    }
    Ok(out)
}

pub(super) fn join(prefix: &str, local: &str) -> String {
    normalized::join(prefix, local)
}

// ---------------------------------------------------------------------------------------------
// Placements: the first placement of each term and the unit of a term

type Chain = Vec<(TermKey, LocalCell)>;

thread_local! {
    static TRIPS: std::cell::Cell<RootTrips> = const { std::cell::Cell::new(RootTrips { unit_builds: 0, units: 0, unit_rows: 0, root_hierarchy_rows: 0, map_types: 0, cable_path_terms: 0, scope_role_nodes: 0, first_placement_cells: 0, placement_name_probes: 0, rack_location_transitions: 0, coverage_transitions: 0, coverage_local_cells: 0, coverage_sample_steps: 0, coverage_rank_slots: 0, parent_first_steps: 0, parent_index_cells: 0, unit_override_placements: 0 }) };
}

/// Trip counters of the unit loops (a test counter, RT-ARCH-1044): how many times the units were
/// built, how many units, and how many rows were copied into the sub-models of the units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RootTrips {
    /// Local cell candidates inspected to choose the first placement of each term.
    pub first_placement_cells: u64,
    /// Segment-boundary name probes in exact placement lookups made by oracle builds.
    pub placement_name_probes: u64,
    /// Distinct child states evaluated by the rack location fold.
    pub rack_location_transitions: u64,
    /// Grouped coverage transitions evaluated by the count.
    pub coverage_transitions: u64,
    /// Local saved cell rows indexed to find adjacent child types.
    pub coverage_local_cells: u64,
    /// Concrete path steps in the bounded coverage witness walk.
    pub coverage_sample_steps: u64,
    /// Local ranked child definitions used to index the slot order for witness selection.
    pub coverage_rank_slots: u64,
    /// Parent edges considered when choosing a first ordinal chain.
    pub parent_first_steps: u64,
    /// Raw local definitions read by the concrete parent edge index.
    pub parent_index_cells: u64,
    /// Context override placements rendered while preparing checking units.
    pub unit_override_placements: u64,
    pub unit_builds: u64,
    pub units: u64,
    pub unit_rows: u64,
    /// Rows of the root hierarchy copied into units.
    pub root_hierarchy_rows: u64,
    /// The cable types whose binary position map was validated (once per type).
    pub map_types: u64,
    /// Scope visits while locating the first cable path.
    pub cable_path_terms: u64,
    /// Hierarchy rows visited while reading scope roles into root units.
    pub scope_role_nodes: u64,
}

/// The counters of this thread since the last [`reset_trips`].
pub fn trips() -> RootTrips {
    TRIPS.with(|t| t.get())
}

/// Zero the counters of this thread.
pub fn reset_trips() {
    TRIPS.with(|t| t.set(RootTrips::default()));
}

pub(super) fn count(f: impl FnOnce(&mut RootTrips)) {
    TRIPS.with(|t| {
        let mut v = t.get();
        f(&mut v);
        t.set(v);
    });
}

/// Each block type at its first placement in the order of the flat instance list (pre-order, cells
/// in order), with the chain of cells that leads there.
fn first_placements(cx: &BuildCx<'_>) -> Vec<(TermKey, Chain)> {
    fn go(
        cx: &BuildCx<'_>,
        term: TermKey,
        chain: &mut Chain,
        seen: &mut HashSet<TermKey>,
        out: &mut Vec<(TermKey, Chain)>,
    ) {
        let ids = cx.ids();
        let cells = ids.first_child_cells(term);
        count(|t| t.first_placement_cells += cells.len() as u64);
        for &cell in cells {
            let child = ids.child(term, cell);
            if seen.insert(child) {
                chain.push((term, cell));
                out.push((child, chain.clone()));
                go(cx, child, chain, seen, out);
                chain.pop();
            }
        }
    }
    let root = cx.ids().root();
    let mut seen = HashSet::from([root]);
    let mut out = vec![(root, Vec::new())];
    go(cx, root, &mut Vec::new(), &mut seen, &mut out);
    out
}

mod placements;
pub(super) use placements::{find_chain, PlacementNames};

/// One placement of a term with the model of the chain of placements down to it, expanded: the
/// flat model restricted to the ancestors of the placement and the placement itself.
pub struct Unit {
    /// The placement's position in the flat instance order (the cell indexes of its chain).
    order: Vec<u32>,
    /// The term and the path of the placement the unit is built at.
    term: TermKey,
    at: String,
    fabric: FabricDef,
    /// The root unit holds this unit's complete hierarchy and scope relations.
    uses_root_hierarchy: bool,
}

const HIERARCHY_TABLES: [Table; 3] = [
    Table::GraphHierarchy,
    Table::TopologyScopes,
    Table::DedicatedLeafRowOrdinals,
];

/// One unit per block type (at its first placement), built once for both root reports.
pub struct Units(Vec<Unit>);

impl Units {
    /// The term and the path of the placement of each unit (the placement a unit's words name).
    pub fn placements(&self) -> Vec<(TermKey, &str)> {
        self.0.iter().map(|u| (u.term, u.at.as_str())).collect()
    }
}

/// The units of the model, for [`root_obligations_with`] and [`invariant_rows_with`].
pub fn root_units(cx: &BuildCx<'_>, model: &Model) -> Result<Units> {
    Units::build(cx, model)
}

impl Units {
    fn build(cx: &BuildCx<'_>, model: &Model) -> Result<Self> {
        count(|t| t.unit_builds += 1);
        let mut units = Vec::new();
        // A root may carry a long hierarchy even when no effective term
        // contributes a scope role. Probe the two indexed tables by term.
        let has_scope_roles = model.terms.keys().any(|&term| {
            [Table::TopologyScopes, Table::DedicatedLeafRowOrdinals]
                .into_iter()
                .any(|table| model.rows_of(term, table).next().is_some())
        });
        let mut renders = has_scope_roles.then(CellRenders::default);
        let has_root_hierarchy = model.terms.contains_key(&cx.ids().root())
            && model
                .rows_of(model.root, Table::GraphHierarchy)
                .next()
                .is_some();
        let ranked_racks = super::rack_hierarchy::RackHierarchy::from_model(model)?;
        let overrides = UnitOverrides::new(model)?;
        let firsts = first_placements(cx);
        for (term, chain) in firsts {
            if model.terms.contains_key(&term) {
                units.push(unit_of(
                    cx,
                    model,
                    renders.as_mut(),
                    term,
                    &chain,
                    has_root_hierarchy,
                    ranked_racks.as_ref(),
                    &overrides,
                )?);
            }
        }
        for (variant, first) in model.natural_first_variant_paths()? {
            let chain = find_chain(cx, &first)?
                .with_context(|| format!("no placement of the design is at {first}"))?;
            units.push(unit_of(
                cx,
                model,
                renders.as_mut(),
                variant,
                &chain,
                has_root_hierarchy,
                ranked_racks.as_ref(),
                &overrides,
            )?);
        }
        units.sort_by(|a, b| a.order.cmp(&b.order));
        Ok(Self(units))
    }
}

/// Select overrides only for the concrete chains root checking already needs.
struct UnitOverrides<'a> {
    legacy: HashMap<&'a str, Vec<&'a PlacementOverride>>,
    contextual: HashMap<TermKey, Vec<&'a ContextOverride<TermKey>>>,
}

impl<'a> UnitOverrides<'a> {
    fn new(model: &'a Model) -> Result<Self> {
        // The old projection checked these references while walking every placement.
        // Check the retained edges once, even for contexts absent from the sample.
        fn check_context(
            model: &Model,
            term: u32,
            ordinal: u32,
            checked: &mut HashSet<(u32, u32)>,
        ) -> Result<()> {
            if checked.insert((term, ordinal)) {
                let variant = model
                    .contexts
                    .terms
                    .get(term as usize)
                    .and_then(|contexts| contexts.get(ordinal as usize))
                    .with_context(|| format!("no variant {ordinal} of term {term}"))?;
                for edge in &variant.edges {
                    check_context(model, edge.parent_term, edge.parent_context, checked)?;
                }
            }
            Ok(())
        }

        let mut legacy: HashMap<_, Vec<_>> = HashMap::new();
        for value in &model.placement_overrides {
            legacy
                .entry(value.placement.as_str())
                .or_default()
                .push(value);
        }
        let mut contextual: HashMap<_, Vec<_>> = HashMap::new();
        let mut checked = HashSet::new();
        for value in &model.context_overrides {
            let base = model
                .terms
                .get(&value.term)
                .and_then(|term| term.variant_of)
                .unwrap_or(value.term);
            check_context(model, base.0, value.context, &mut checked)?;
            contextual.entry(base).or_default().push(value);
        }
        Ok(Self { legacy, contextual })
    }

    fn on_chain(
        &self,
        cx: &BuildCx<'_>,
        model: &Model,
        chain: &Chain,
        order: &[u32],
        paths: &[String],
    ) -> Vec<PlacementOverride> {
        let mut selected = Vec::new();
        let ids = cx.ids();
        for (depth, path) in paths.iter().enumerate() {
            selected.extend(
                self.legacy
                    .get(path.as_str())
                    .into_iter()
                    .flatten()
                    .map(|&value| value.clone()),
            );
            let base = depth.checked_sub(1).map_or(ids.root(), |i| {
                let (term, cell) = chain[i];
                ids.child(term, cell)
            });
            for value in self.contextual.get(&base).into_iter().flatten() {
                if model
                    .contexts
                    .is_chain(base.0, value.context, &order[..depth])
                {
                    count(|trips| trips.unit_override_placements += 1);
                    selected.push(PlacementOverride {
                        placement: path.clone(),
                        table: value.table,
                        key: value.key.clone(),
                        pointer: value.pointer.clone(),
                        kind: value.kind,
                        value: value.value.clone(),
                    });
                }
            }
        }
        selected
    }
}

#[allow(clippy::too_many_arguments)]
fn unit_of(
    cx: &BuildCx<'_>,
    model: &Model,
    renders: Option<&mut CellRenders>,
    term: TermKey,
    chain: &Chain,
    has_root_hierarchy: bool,
    ranked_racks: Option<&super::rack_hierarchy::RackHierarchy<'_>>,
    overrides: &UnitOverrides<'_>,
) -> Result<Unit> {
    let ids = cx.ids();
    let mut placements = vec![Placement {
        parent: None,
        local: String::new(),
        term: model.root,
    }];
    let mut paths = vec![String::new()];
    for (depth, (parent_term, cell)) in chain.iter().enumerate() {
        let local = ids.paths(*parent_term).render(*cell);
        let path = join(&paths[depth], &local);
        let last = depth + 1 == chain.len();
        let actual = if last && term.0 as usize >= ids.len() {
            term
        } else {
            model
                .variant_term_at(&path)
                .unwrap_or_else(|| ids.child(*parent_term, *cell))
        };
        placements.push(Placement {
            parent: Some(depth),
            local,
            term: actual,
        });
        paths.push(path);
    }
    // A chain without any local hierarchy, role or ordinal rows sees exactly the root's
    // hierarchy. When the chain adds any of these rows, it still needs its explicit parents.
    let compact_rows = if let Some(frontier) = ranked_racks {
        let mut addresses: BTreeSet<String> = paths.iter().cloned().collect();
        let mut needs_hierarchy = false;
        for (placement, path) in placements.iter().zip(&paths) {
            for table in [Table::TopologyScopes, Table::DedicatedLeafRowOrdinals] {
                for (key, _) in model.rows_of(placement.term, table) {
                    needs_hierarchy = true;
                    addresses.insert(normalized::absolutize_str(key, path));
                }
            }
            for (_, rack) in model.rows_of(placement.term, Table::Racks) {
                for field in ["id", "row"] {
                    if let Some(target) = rack[field].as_str() {
                        addresses.insert(normalized::absolutize_str(target, path));
                    }
                }
            }
        }
        let mut rows = frontier.projected_rows(addresses.iter().map(String::as_str))?;
        if frontier.parent().is_empty() && needs_hierarchy && rows.is_empty() {
            // The validator distinguishes an absent target in a known hierarchy from
            // a design with no hierarchy. One real root node establishes its presence.
            rows.push((
                crate::normalize::ordinal(0),
                frontier.relative(frontier.at(0)?)?,
            ));
        }
        rows
    } else {
        Vec::new()
    };
    let uses_root_hierarchy = has_root_hierarchy
        && compact_rows.is_empty()
        && !chain.is_empty()
        && placements[1..].iter().all(|placement| {
            HIERARCHY_TABLES
                .iter()
                .all(|&table| model.rows_of(placement.term, table).next().is_none())
        });
    let used: BTreeSet<TermKey> = placements.iter().map(|p| p.term).collect();
    // The tables the whole model has, so the view of the internal topology keeps its shape.
    let mut present: BTreeSet<Table> = model.present.clone();
    present.remove(&Table::PlacementFrames);
    let mut rows = BTreeMap::new();
    let mut root_hierarchy_rows = 0;
    for &t in &used {
        for table in Table::ALL.iter().copied().filter(|t| !t.is_term_only()) {
            if uses_root_hierarchy && HIERARCHY_TABLES.contains(&table) {
                continue;
            }
            let before = rows.len();
            for (key, value) in model.rows_of(t, table) {
                rows.insert(
                    RowKey {
                        term: t,
                        table,
                        key: key.to_owned(),
                    },
                    value.clone(),
                );
            }
            if t == model.root && table == Table::GraphHierarchy {
                root_hierarchy_rows += (rows.len() - before) as u64;
            }
        }
    }
    if let Some(racks) = ranked_racks {
        for (key, value) in compact_rows {
            for table in [Table::GraphHierarchy, Table::TopoHierarchy]
                .into_iter()
                .filter(|table| present.contains(table))
            {
                rows.insert(
                    RowKey {
                        term: racks.owner(),
                        table,
                        key: key.clone(),
                    },
                    value.clone(),
                );
            }
        }
    }
    count(|t| {
        t.units += 1;
        t.unit_rows += rows.len() as u64;
        t.root_hierarchy_rows += root_hierarchy_rows;
    });
    let order: Vec<_> = chain.iter().map(|(_, cell)| cell.0).collect();
    let placement_overrides = overrides.on_chain(cx, model, chain, &order, &paths);
    let sub = Model {
        terms: used
            .iter()
            .map(|t| {
                (
                    *t,
                    model.terms.get(t).cloned().unwrap_or_else(|| Term {
                        label: ids.name(*t).to_owned(),
                        variant_of: None,
                        reason: None,
                    }),
                )
            })
            .collect(),
        placements,
        placement_counts: BTreeMap::new(),
        variant_contexts: BTreeMap::new(),
        contexts: Default::default(),
        context_overrides: Vec::new(),
        rows,
        cells: BTreeMap::new(),
        placement_overrides,
        root: model.root,
        root_facts: model
            .root_facts
            .iter()
            .filter(|(name, _)| name.as_str() != super::rack_hierarchy::FACT)
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        present,
        orders: model.orders.clone(),
        components_indexed: model.components_indexed,
        ranks: BTreeMap::new(),
    };
    let mut fabric = crate::normalize::expand(&sub).with_context(|| {
        format!(
            "the unit of {} at {}",
            ids.name(term),
            paths.last().map_or("", String::as_str)
        )
    })?;
    // The roles of the nodes of every placement of the chain (the siblings of the chain's cells are
    // not placements of the unit).
    if let Some(renders) = renders.filter(|_| !uses_root_hierarchy) {
        for (depth, placement) in sub.placements.iter().enumerate() {
            let base = depth
                .checked_sub(1)
                .map_or(ids.root(), |i| ids.child(chain[i].0, chain[i].1));
            scope_roles_below(
                cx,
                model,
                renders,
                base,
                placement.term,
                &paths[depth],
                &mut fabric,
            )?;
        }
    }
    Ok(Unit {
        order,
        term,
        at: paths.last().cloned().unwrap_or_default(),
        fabric,
        uses_root_hierarchy,
    })
}

/// The rendered local path of each cell of a term, indexed by the render: the first cell (in index
/// order) whose render is `rest` or a leading part of `rest` up to a `/` is found by looking up
/// the candidates in `rest`, instead of rendering every cell of the term for every node.
#[derive(Default)]
struct CellRenders(HashMap<TermKey, HashMap<String, u32>>);

impl CellRenders {
    fn first_cell_on(
        &mut self,
        cx: &BuildCx<'_>,
        term: TermKey,
        rest: &str,
    ) -> Option<(LocalCell, String)> {
        let ids = cx.ids();
        let index = self.0.entry(term).or_insert_with(|| {
            let mut index = HashMap::new();
            for i in 0..ids.block(term).cells.len() {
                index
                    .entry(ids.paths(term).render(LocalCell(i as u32)))
                    .or_insert(i as u32);
            }
            index
        });
        rest.match_indices('/')
            .map(|(at, _)| &rest[..at])
            .chain(std::iter::once(rest))
            .filter_map(|r| index.get(r).map(|i| (*i, r)))
            .min_by_key(|(i, _)| *i)
            .map(|(i, r)| (LocalCell(i), r.to_owned()))
    }
}

/// The scope role and the dedicated leaf-row ordinal of a node are rows of the placement of the
/// node itself, a term below the one that holds the node: a unit holds the chain down to a
/// placement, so the roles of the nodes that placement holds are read from the placements below
/// it (the cell a node names, found through the cells that its path passes).
fn scope_roles_below(
    cx: &BuildCx<'_>,
    model: &Model,
    renders: &mut CellRenders,
    base: TermKey,
    rows_term: TermKey,
    path: &str,
    fabric: &mut FabricDef,
) -> Result<()> {
    let ids = cx.ids();
    let mut visited = 0;
    for (_, row) in model.rows_of(rows_term, Table::GraphHierarchy) {
        visited += 1;
        let node = row["path"].as_str().unwrap_or_default();
        let absolute = normalized::absolutize_str(node, path);
        let (mut term, mut rest, mut owner) = (base, below(node), path.to_owned());
        while !rest.is_empty() {
            let Some((cell, render)) = renders.first_cell_on(cx, term, &rest) else {
                break;
            };
            owner = join(&owner, &render);
            let child = ids.child(term, cell);
            if rest == render {
                let holder = model.variant_term_at(&owner).unwrap_or(child);
                for (key, value) in model.rows_of(holder, Table::TopologyScopes) {
                    if below(key).is_empty() {
                        fabric
                            .topology_scopes
                            .insert(absolute.clone(), serde_json::from_value(value.clone())?);
                    }
                }
                for (key, value) in model.rows_of(holder, Table::DedicatedLeafRowOrdinals) {
                    if below(key).is_empty() {
                        fabric
                            .dedicated_leaf_row_ordinals
                            .insert(absolute.clone(), serde_json::from_value(value.clone())?);
                    }
                }
                break;
            }
            rest = rest[render.len() + 1..].to_owned();
            term = child;
        }
    }
    count(|trips| trips.scope_role_nodes += visited);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The words

/// The error of `validate_fabricdef_root` for an unmet obligation of the build's source class.
fn unmet(obligation: &'static str, reason: impl std::fmt::Display) -> anyhow::Error {
    anyhow!(
        "FabricDef root from source 'structure-build' fails obligation '{obligation}': {reason}"
    )
    .context("Build FabricDef root validation failed")
}

fn refused(check: &str, step: &'static str) -> Outcome {
    Outcome::Refused {
        check: check.to_owned(),
        step,
    }
}

// ---------------------------------------------------------------------------------------------
// The obligations

/// The 14 obligations of the trust root, in the flat order (`validate_fabricdef_root`). The first
/// failure is the error, in the flat words ("Build FabricDef root validation failed: ...").
///
/// Order: 1 reachability domains (refused: step 5c), 2 binary cable position maps, 3 NVLink
/// ownership, 4 source origins, 5 unique identities, 6 explicit port banks, 7 connection
/// endpoints, 8 mated connector pairs, 9 device geometry, 10 physical row topology scope, 11 cable
/// lengths (refused: step 5c), 12 connector catalog, 13 binary cable position maps again, 14
/// cable assemblies. Those that read a `FabricDef` run the flat function on the units of the
/// model, in the order of the first placements of the block types.
pub fn root_obligations(cx: &BuildCx<'_>, model: &Model) -> Result<RootReport> {
    root_obligations_with(cx, model, &root_units(cx, model)?, false)
}

/// The whole-model rows of the root: what `whole_model_checks::required_domains` and
/// `cable_lengths` decide, from the composed `Domains` fact and the rows, never from a listing of
/// placements. `decided` says the ladder has already run them with a pass (its L step), so they
/// are not run again.
struct WholeModel {
    domains: Result<Outcome>,
    lengths: Result<()>,
}

impl WholeModel {
    fn of(cx: &BuildCx<'_>, model: &Model, decided: bool) -> Self {
        if decided {
            return Self {
                domains: Ok(Outcome::Passed),
                lengths: Ok(()),
            };
        }
        let domains = match super::whole_model_checks::required_domains(cx, model) {
            Ok(()) => Ok(Outcome::Passed),
            // A check the term track does not decide yet keeps its own words.
            Err(error) if super::uncomposed::is_uncomposed(&error) => {
                Ok(refused(&format!("{error:#}"), "uncomposed"))
            }
            Err(error) => Err(anyhow!("invalid native reachability domains: {error:#}")
                .context("Build FabricDef root validation failed")),
        };
        Self {
            domains,
            lengths: super::whole_model_checks::cable_lengths(cx, model),
        }
    }
}

/// [`root_obligations`] over the units of [`root_units`].
pub fn root_obligations_with(
    cx: &BuildCx<'_>,
    model: &Model,
    units: &Units,
    decided: bool,
) -> Result<RootReport> {
    let types = cable_types(model)?;
    let whole = WholeModel::of(cx, model, decided);
    let mut out: Vec<(&'static str, Outcome)> = Vec::with_capacity(14);
    // 1: the reachability domains are the composed `Domains` fact (`required_domains`).
    out.push(("reachability-domains", whole.domains?));
    let maps = binary_maps(cx, &types)?;
    out.push(("binary-cable-position-maps", maps.clone()));
    // The projection is computed per owner by `internal::term_rows` (`lowered.projection` is an
    // error of `term_lower`): a model that exists has passed it (the table).
    out.push(("nvlink-ownership", Outcome::Passed));
    // Source origins are the origins of the devices and cables the fabric lists, so they name
    // entities it holds by construction (the table).
    out.push(("source-origins", Outcome::Passed));
    // The root unit checks the identities of the shared hierarchy. The other identities are
    // checked in every unit, including units that reuse it.
    for unit in &units.0 {
        fabric_model::codec::validate_runtime_fabric_identities(
            &unit.fabric,
            fabric_model::codec::DocumentContext::new("root FabricDef", "1"),
        )
        .map_err(|error| unmet("unique-identities", error))?;
    }
    out.push(("unique-identities", Outcome::Passed));
    for unit in &units.0 {
        check_words::explicit_port_banks(&unit.fabric)
            .map_err(|reason| unmet("explicit-port-banks", reason))?;
    }
    out.push(("explicit-port-banks", Outcome::Passed));
    // An end of a connection is the outer terminal of a lane of a cable: a port of a device or a
    // terminal the model lists, and the two ends of a lane are two terminals.
    out.push(("connection-endpoints", Outcome::Passed));
    // A plain cable states two connectors with its path as the mate key and one medium.
    out.push(("mated-connector-pairs", Outcome::Passed));
    for unit in &units.0 {
        check_words::device_geometry(&unit.fabric)
            .map_err(|reason| unmet("device-geometry", reason))?;
    }
    out.push((
        "device-geometry",
        if any_row(model, Table::DeviceGeometry) {
            Outcome::Passed
        } else {
            Outcome::NotApplicable("the native lowering writes no device_geometry record")
        },
    ));
    let physical_row_error = |reason| unmet("physical-row-topology-scope", reason);
    let reuse_hierarchy = units.0.iter().any(|unit| unit.uses_root_hierarchy);
    let mut root_topology: Option<check_words::PhysicalRowTopology<'_>> = None;
    for unit in &units.0 {
        if unit.uses_root_hierarchy {
            root_topology
                .as_ref()
                .expect("the root unit precedes every descendant")
                .check_racks(&unit.fabric.racks)
                .map_err(physical_row_error)?;
        } else {
            let topology = check_words::PhysicalRowTopology::build(&unit.fabric)
                .map_err(physical_row_error)?;
            topology
                .check_racks(&unit.fabric.racks)
                .map_err(physical_row_error)?;
            if reuse_hierarchy && unit.order.is_empty() {
                root_topology = Some(topology);
            }
        }
    }
    out.push(("physical-row-topology-scope", Outcome::Passed));
    // 11: the cable lengths are the rows of the cable types and the internal links.
    whole
        .lengths
        .map_err(|reason| unmet("cable-lengths", format!("{reason:#}")))?;
    out.push(("cable-lengths", Outcome::Passed));
    let mut skeleton = FabricDef::new(&cx.design().top);
    skeleton.authored_connectors = cx.registry().authored_connectors();
    let catalog = skeleton
        .checked_connector_catalog()
        .map_err(anyhow::Error::msg)?;
    if catalog.authored() != skeleton.authored_connectors.as_slice() {
        return Err(unmet(
            "connector-catalog",
            check_words::CONNECTOR_CATALOG_DIFFERS,
        ));
    }
    out.push(("connector-catalog", Outcome::Passed));
    out.push(("binary-cable-position-maps", maps));
    out.push((
        "cable-assemblies",
        if decided {
            Outcome::Passed
        } else if types.values().any(|t| t.harness.is_some()) {
            super::assemblies::check(cx, model)
                .map_err(|error| unmet("cable-assemblies", format!("{error:#}")))?;
            Outcome::Passed
        } else {
            Outcome::NotApplicable("no cable type is a harness, so the model has no assembly")
        },
    ));
    debug_assert_eq!(out.len(), 14);
    Ok(RootReport { obligations: out })
}

/// Obligations 2 and 13: the binary cable position maps exist only for a cable specification
/// with a `position_map`.
///
/// A map is a fact of its cable type, and every placement of the type writes the same two
/// connectors from it, so the flat function (`validate_binary_cable_position_maps`) holds at each
/// placement when it holds for the type: its shape, two ends of the MPO8 connector and fiber
/// medium (RT-ARCH-1013). A type that fails is worded at its least placement.
pub(super) fn binary_maps_of(cx: &BuildCx<'_>, model: &Model) -> Result<Outcome> {
    binary_maps(cx, &cable_types(model)?)
}

fn binary_maps(cx: &BuildCx<'_>, types: &BTreeMap<TermKey, Arc<CableTypeRow>>) -> Result<Outcome> {
    // The maps are validated once per cable type, never per placement (RT-ARCH-1053): the shape,
    // the two ends and the MPO8 fiber ownership are facts of the type. The ownership by mate key
    // holds by construction (a connector's mate key and authored cable id are its cable's path,
    // one pair per placement). The failure reported is that of the first owner in natural path
    // order, the least placement of the type.
    let mut validated = false;
    let mut first: Option<(String, String)> = None;
    for (term, ty) in types {
        let Some(map) = &ty.binary_map else { continue };
        let Some(owner) = super::whole_model_checks::least_placement(cx, *term) else {
            continue;
        };
        validated = true;
        count(|t| t.map_types += 1);
        if let Some(words) = binary_map_words(&owner, ty, map) {
            if first.as_ref().is_none_or(|(least, _)| {
                fabric_model::path_order::compare_paths(&owner, least).is_lt()
            }) {
                first = Some((owner, words));
            }
        }
    }
    match first {
        Some((_, words)) => Err(unmet("binary-cable-position-maps", words)),
        None if validated => Ok(Outcome::Passed),
        None => Ok(Outcome::NotApplicable(
            "no bound cable specification has a position_map",
        )),
    }
}

/// The words of `validate_binary_cable_position_maps` for the map of a cable type at its first
/// placement `owner`, or `None` when the map is valid.
fn binary_map_words(
    owner: &str,
    ty: &CableTypeRow,
    map: &fabric_model::binary_cable_map::BinaryCablePositionMap,
) -> Option<String> {
    use fabric_model::identifier_escape::escape;
    if let Err(error) = map.validate_shape() {
        return Some(format!("binary cable {owner}: {error}"));
    }
    // The connector ids of the map are spelled relative to the cable: REL / lane group.
    let end_id = |end: &super::routes::EndType| format!("{REL}/{}", escape(&end.name));
    let end_of = |id: &str| ty.ends.iter().find(|end| end_id(end) == id);
    let (a, b) = (map.connector_a.to_string(), map.connector_b.to_string());
    let Some(end_a) = end_of(&a) else {
        return Some("binary map end a is missing".to_owned());
    };
    let Some(end_b) = end_of(&b) else {
        return Some("binary map end b is missing".to_owned());
    };
    if ty.ends.len() != 2
        || end_a.connector != "Mpo8"
        || end_b.connector != "Mpo8"
        || ty.medium != fabric_model::CableMedium::Fiber
        || ty.harness.is_some()
    {
        return Some(format!(
            "binary cable {owner} map requires exclusive two-ended MPO8 fiber ownership"
        ));
    }
    None
}

// ---------------------------------------------------------------------------------------------
// The paths of a design

/// The first cable in the order its flat diagnostic uses. Two-ended cables
/// use natural mate-key order. Strand assemblies retain their path order.
pub(super) fn least_cable_of(
    cx: &BuildCx<'_>,
    cells: &CableCells,
    harness: bool,
) -> Option<String> {
    let compare = if harness {
        str::cmp
    } else {
        fabric_model::path_order::compare_paths
    };
    let mut suffixes = least_cable_suffixes(cx, cells, harness, compare);
    suffixes[cx.ids().root().0 as usize].take()
}

/// The least relative cable path below each term. All placements of a term
/// use the same suffix. The caller adds the prefix only at the chosen cell.
fn least_cable_suffixes(
    cx: &BuildCx<'_>,
    cells: &CableCells,
    harness: bool,
    compare: fn(&str, &str) -> std::cmp::Ordering,
) -> Vec<Option<String>> {
    let ids = cx.ids();
    let mut suffixes: Vec<Option<String>> = vec![None; ids.len()];
    for level in ids.levels() {
        for &term in level {
            count(|trips| trips.cable_path_terms += 1);
            let paths = ids.paths(term);
            let own = cells
                .get(&term)
                .into_iter()
                .flatten()
                .filter(|(_, ty)| ty.harness.is_some() == harness)
                .map(|(cell, _)| paths.render(*cell));
            let below = (0..ids.block(term).cells.len()).filter_map(|index| {
                let cell = LocalCell(index as u32);
                let child = ids.child(term, cell);
                let suffix = suffixes[child.0 as usize].as_deref()?;
                Some(join(&paths.render(cell), suffix))
            });
            suffixes[term.0 as usize] = own.chain(below).min_by(|a, b| compare(a, b));
        }
    }
    suffixes
}

/// Racks that have an envelope and a position, by the rule of the flat reach index
/// (`CableReachIndex::build`): an envelope, then an orientation (an error of the whole index, so
/// counted: the consumer refuses) or a position, authored in the row or given by a frame that
/// covers the rack.
fn located_racks(cx: &BuildCx<'_>, model: &Model) -> Result<u128> {
    use super::context_index::ContextIndex;

    #[derive(Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
    struct Claims {
        frames: Vec<String>,
        racks: Vec<String>,
    }

    /// Route only explicitly named geometry to individual cells. Empty claims are shared.
    fn named_children(
        cx: &BuildCx<'_>,
        term: TermKey,
        frames: &[String],
        racks: &[String],
    ) -> Result<BTreeMap<LocalCell, Claims>> {
        let mut children = BTreeMap::<LocalCell, Claims>::new();
        for (paths, is_frame) in [(frames, true), (racks, false)] {
            for path in paths {
                for (cell, end) in placements::matching_children(cx, term, path)? {
                    let suffix = path[end..].strip_prefix('/').unwrap_or("").to_owned();
                    let child = children.entry(cell).or_default();
                    if is_frame {
                        child.frames.push(suffix)
                    } else {
                        child.racks.push(suffix)
                    }
                }
            }
        }
        Ok(children)
    }

    type State = (TermKey, u32, Claims);
    type GeometryOverrides<'a> = HashMap<(TermKey, u32, &'a str, &'a str), bool>;
    fn go(
        cx: &BuildCx<'_>,
        model: &Model,
        contexts: &ContextIndex,
        overrides: &GeometryOverrides<'_>,
        memo: &mut HashMap<State, u128>,
        state: State,
    ) -> Result<u128> {
        if let Some(n) = memo.get(&state) {
            return Ok(*n);
        }
        let (term, context, inherited) = &state;
        let effective = contexts.rows_term(*term, *context);
        let mut frames = inherited.frames.clone();
        frames.extend(
            model
                .rows_of(effective, Table::PlacementFrames)
                .map(|(key, _)| below(key)),
        );
        frames.sort();
        frames.dedup();
        let mut racks = inherited.racks.clone();
        let mut total = 0u128;
        for (key, row) in model.rows_of(effective, Table::Racks) {
            let stated = |field, pointer| {
                overrides
                    .get(&(effective, *context, key, pointer))
                    .copied()
                    .unwrap_or_else(|| row.get(field).is_some_and(|value| !value.is_null()))
            };
            if !stated("envelope_mm", "/envelope_mm") {
                continue;
            }
            if stated("position_3d", "/position_3d") || stated("orientation", "/orientation") {
                total += 1;
            } else if let Some(id) = row["id"].as_str() {
                racks.push(below(id));
            }
        }
        // A parent frame supplies the basis for composing its child frames.
        // It supplies a rack position only where a clause names that rack.
        racks.sort();
        racks.dedup();
        racks.retain(|rack| {
            let located = frames.binary_search(rack).is_ok();
            total += u128::from(located);
            !located
        });
        let ids = cx.ids();
        let mut defaults = contexts.child_weights(ids, *term, *context);
        let mut states = BTreeMap::<State, u128>::new();
        for (cell, claims) in named_children(cx, *term, &frames, &racks)? {
            let child = ids.child(*term, cell);
            let child_context = contexts.child_context(*term, *context, cell, child);
            *defaults
                .get_mut(&(child, child_context))
                .context("missing rack child context")? -= 1;
            *states.entry((child, child_context, claims)).or_default() += 1;
        }
        for ((child, child_context), weight) in defaults {
            if weight != 0 {
                states.insert((child, child_context, Claims::default()), weight);
            }
        }
        for (child_state, weight) in states {
            count(|trips| trips.rack_location_transitions += 1);
            let located = go(cx, model, contexts, overrides, memo, child_state)?;
            total = located
                .checked_mul(weight)
                .and_then(|n| total.checked_add(n))
                .context("the located rack count overflows")?;
        }
        memo.insert(state, total);
        Ok(total)
    }
    let overrides = model
        .context_overrides
        .iter()
        .filter_map(|over| {
            (over.table == Table::Racks
                && matches!(
                    over.pointer.as_str(),
                    "/envelope_mm" | "/position_3d" | "/orientation"
                ))
            .then_some((
                (
                    over.term,
                    over.context,
                    over.key.as_str(),
                    over.pointer.as_str(),
                ),
                !over.value.is_null(),
            ))
        })
        .collect();
    go(
        cx,
        model,
        &ContextIndex::new(model),
        &overrides,
        &mut HashMap::new(),
        (cx.ids().root(), 0, Claims::default()),
    )
}

/// What `verify.CableLengthFeasibility` counts, from the rows of the model and the block tree.
pub fn cable_reach_counts(cx: &BuildCx<'_>, model: &Model) -> Result<CableReachCounts> {
    let types = cable_types(model)?;
    let cells = cable_cells(cx, model, &types)?;
    let ids = cx.ids();
    let (mut plain, mut strand) = (0u128, 0u128);
    for (term, list) in &cells {
        let placed = ids.block(*term).placements;
        for (_, ty) in list {
            match &ty.harness {
                None => plain += placed,
                Some(h) if h.template.members.is_empty() => strand += placed,
                Some(_) => {}
            }
        }
    }
    let first_cable = (plain + strand <= MAX_ASSESSED_CABLES)
        .then(|| least_cable_of(cx, &cells, false))
        .flatten();
    Ok(CableReachCounts {
        connectors: plain * 2,
        assemblies_without_members: strand,
        located_racks: located_racks(cx, model)?,
        first_cable,
    })
}

/// What `verify.RackPlacementCoverage` counts: the top-level devices (no device ancestor) and
/// those placed (the node or an ancestor has a rack placement or a typed rack-elevation absence).
///
/// A placement row is keyed by the path of its device, and lives in the deepest term that holds
/// that path with its rack (a device inside a tray is keyed in the term of the rack): so what an
/// ancestor term covers is carried down to the terms below as the paths still to be met. The
/// count is a recursion over the cells of the block types, memoized by the term and what comes
/// down to it, and corrected for the variant terms by one walk of the chain of each of their
/// placements.
pub fn placement_counts(cx: &BuildCx<'_>, model: &Model) -> Result<PlacementCounts> {
    placement_counts_with_work(cx, model).map(|(counts, _)| counts)
}

/// [`placement_counts`] and its work: the number of (term, context, what reaches it) states the
/// recursion visited, which does not grow with the placement count.
pub fn placement_counts_with_work(
    cx: &BuildCx<'_>,
    model: &Model,
) -> Result<(PlacementCounts, usize)> {
    let ranked = super::rack_hierarchy::RackHierarchy::from_model(model)?;
    let device = |term| placement_device(cx, term);
    let mut fold = PlacementFold::new(CoverageSource::Source(cx), model, &device, ranked.as_ref());
    let counts = fold.count()?;
    Ok((counts, fold.work()))
}

pub(super) fn placement_device(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
    let bound = cx.get::<Bound>(term)?;
    Ok(bound_of(&bound)
        .and_then(|b| crate::verilog::hierarchy_node_kind(&b.specification))
        .is_some_and(|kind| kind.is_device()))
}

pub(super) type DeviceAt<'a> = dyn Fn(TermKey) -> Result<bool> + 'a;

pub(super) enum CoverageSource<'a> {
    Source(&'a BuildCx<'a>),
    Saved(&'a Model),
}

impl<'a> CoverageSource<'a> {
    pub(super) fn structure(&self) -> &'a dyn super::wiring::Structure {
        match self {
            Self::Source(cx) => *cx,
            Self::Saved(model) => *model,
        }
    }
}

type CoverageState = (TermKey, u32, Down);

#[derive(Default)]
struct CoverageClaims {
    covered: bool,
    pending: Vec<String>,
}

struct CoverageAnswer {
    totals: (u128, u128),
    claims: BTreeMap<LocalCell, CoverageClaims>,
}

/// The count and bounded witnesses read the same effective rows and child states.
pub(super) struct PlacementFold<'a> {
    source: CoverageSource<'a>,
    model: &'a Model,
    device_at: &'a DeviceAt<'a>,
    ranked: Option<&'a super::rack_hierarchy::RackHierarchy<'a>>,
    pub(super) index: ContextIndex,
    names: placements::PlacementNames<'a>,
    saved_starts: HashMap<TermKey, Vec<LocalCell>>,
    done: HashMap<CoverageState, CoverageAnswer>,
}

impl<'a> PlacementFold<'a> {
    pub(super) fn new(
        source: CoverageSource<'a>,
        model: &'a Model,
        device_at: &'a DeviceAt<'a>,
        ranked: Option<&'a super::rack_hierarchy::RackHierarchy<'a>>,
    ) -> Self {
        Self {
            source,
            model,
            device_at,
            ranked,
            index: ContextIndex::new(model),
            names: placements::PlacementNames::new(model),
            saved_starts: HashMap::new(),
            done: HashMap::new(),
        }
    }

    pub(super) fn count(&mut self) -> Result<PlacementCounts> {
        let (top_level_devices, placed) =
            self.cover(self.source.structure().root(), 0, Down::default())?;
        Ok(PlacementCounts {
            top_level_devices,
            placed,
        })
    }

    pub(super) fn work(&self) -> usize {
        self.done.len()
    }

    fn saved_child_starts(&mut self, term: TermKey) -> &[LocalCell] {
        self.saved_starts.entry(term).or_insert_with(|| {
            let cells = self.model.cells_of(term);
            count(|trips| trips.coverage_local_cells += cells.len() as u64);
            let mut prior = None;
            cells
                .iter()
                .enumerate()
                .filter_map(|(i, cell)| {
                    let boundary = prior.replace(cell.child) != Some(cell.child);
                    boundary.then_some(LocalCell(i as u32))
                })
                .collect()
        })
    }

    fn child_weights(&mut self, term: TermKey, context: u32) -> BTreeMap<(TermKey, u32), u128> {
        match self.source {
            CoverageSource::Source(cx) => self.index.child_weights(cx.ids(), term, context),
            CoverageSource::Saved(model) => {
                self.saved_child_starts(term);
                let cells = model.cells_of(term);
                self.index.child_weights_at(
                    term,
                    context,
                    cells.len(),
                    &self.saved_starts[&term],
                    |cell| cells[cell.index()].child,
                )
            }
        }
    }

    pub(super) fn matching(&self, term: TermKey, path: &str) -> Result<Vec<(LocalCell, usize)>> {
        match self.source {
            CoverageSource::Source(cx) => placements::matching_children(cx, term, path),
            CoverageSource::Saved(_) => Ok(self.names.matching(term, path)),
        }
    }

    fn claims(
        &self,
        term: TermKey,
        rows: TermKey,
        down: &Down,
    ) -> Result<BTreeMap<LocalCell, CoverageClaims>> {
        let mut claims = BTreeMap::<_, CoverageClaims>::new();
        for path in down
            .pending
            .iter()
            .cloned()
            .chain(cover_keys(self.model, rows))
        {
            for (cell, end) in self.matching(term, &path)? {
                let claim = claims.entry(cell).or_default();
                if end == path.len() {
                    claim.covered = true;
                } else {
                    claim.pending.push(path[end + 1..].to_owned());
                }
            }
        }
        for claim in claims.values_mut() {
            claim.pending.sort();
            claim.pending.dedup();
        }
        Ok(claims)
    }

    fn child_state(
        &self,
        parent: TermKey,
        child: TermKey,
        context: u32,
        down: &Down,
        claim: Option<&CoverageClaims>,
    ) -> Result<CoverageState> {
        let own = self.index.rows_term(child, context);
        let device = (self.device_at)(child)?;
        let covered = down.covered
            || claim.is_some_and(|claim| claim.covered)
            || directly_covered(self.model, own);
        let frontier = match self.ranked.filter(|r| down.at_ranked_parent(parent, r)) {
            Some(r) => match r.frontier_kind(child) {
                Some(NodeKind::Rack) => Frontier::Rack,
                Some(kind) if kind.is_device() && !down.device => Frontier::Device,
                Some(_) => Frontier::Outside,
                None => Frontier::Transparent,
            },
            None => Frontier::Outside,
        };
        Ok((
            child,
            context,
            Down {
                frontier,
                device: down.device || device,
                covered,
                pending: claim.map_or_else(Vec::new, |claim| claim.pending.clone()),
            },
        ))
    }

    /// Resolve one selected witness using the claims already scattered by the count.
    pub(super) fn descend(
        &mut self,
        parent: TermKey,
        context: u32,
        cell: LocalCell,
        down: &Down,
    ) -> Result<CoverageState> {
        count(|trips| trips.coverage_sample_steps += 1);
        self.cover(parent, context, down.clone())?;
        let child = self.source.structure().child(parent, cell);
        let child_context = self.index.child_context(parent, context, cell, child);
        let claim = self.done[&(parent, context, down.clone())]
            .claims
            .get(&cell);
        self.child_state(parent, child, child_context, down, claim)
    }

    /// Raw ordinal spans whose counted subtree can produce an unplaced witness.
    pub(super) fn unplaced_spans(
        &mut self,
        term: TermKey,
        context: u32,
        down: &Down,
    ) -> Result<Vec<Range<usize>>> {
        self.cover(term, context, down.clone())?;
        let structure = self.source.structure();
        let starts = match self.source {
            CoverageSource::Source(cx) => cx.ids().child_run_starts(term),
            CoverageSource::Saved(_) => {
                self.saved_child_starts(term);
                &self.saved_starts[&term]
            }
        };
        let claims = &self.done[&(term, context, down.clone())].claims;
        let spans =
            self.index
                .child_spans_at(term, context, structure.cell_count(term), starts, |cell| {
                    structure.child(term, cell)
                });
        let mut selected: Vec<Range<usize>> = Vec::new();
        for (span, child, child_context) in spans {
            let mut retain = |range: Range<usize>, claim: Option<&CoverageClaims>| -> Result<()> {
                if range.is_empty() {
                    return Ok(());
                }
                let state = self.child_state(term, child, child_context, down, claim)?;
                let (devices, placed) = self
                    .done
                    .get(&state)
                    .context("missing counted child placement coverage")?
                    .totals;
                if devices > placed {
                    if let Some(last) = selected.last_mut().filter(|last| last.end == range.start) {
                        last.end = range.end;
                    } else {
                        selected.push(range);
                    }
                }
                Ok(())
            };
            let mut next = span.start;
            for (&cell, claim) in claims
                .range(LocalCell(span.start as u32)..)
                .take_while(|(cell, _)| cell.index() < span.end)
            {
                retain(next..cell.index(), None)?;
                retain(cell.index()..cell.index() + 1, Some(claim))?;
                next = cell.index() + 1;
            }
            retain(next..span.end, None)?;
        }
        Ok(selected)
    }

    pub(super) fn cover(
        &mut self,
        term: TermKey,
        context: u32,
        down: Down,
    ) -> Result<(u128, u128)> {
        let state = (term, context, down);
        if let Some(answer) = self.done.get(&state) {
            return Ok(answer.totals);
        }
        if self.done.len() > 1_000_000 {
            bail!("the covered paths of the design are too many to compose the placement coverage");
        }
        let (_, _, down) = &state;
        let rows = self.index.rows_term(term, context);
        let (mut top, mut placed) = local_cover(self.model, rows, down);
        if down.frontier == Frontier::Device {
            top += 1;
            placed += u128::from(down.covered);
        }
        let mut defaults = self.child_weights(term, context);
        let claims = self.claims(term, rows, down)?;
        let mut children = BTreeMap::<CoverageState, u128>::new();
        for (&cell, claim) in &claims {
            let child = self.source.structure().child(term, cell);
            let child_context = self.index.child_context(term, context, cell, child);
            let weight = defaults
                .get_mut(&(child, child_context))
                .context("missing coverage child context")?;
            *weight = weight
                .checked_sub(1)
                .context("missing coverage child placement")?;
            *children
                .entry(self.child_state(term, child, child_context, down, Some(claim))?)
                .or_default() += 1;
        }
        for ((child, child_context), weight) in defaults {
            if weight != 0 {
                *children
                    .entry(self.child_state(term, child, child_context, down, None)?)
                    .or_default() += weight;
            }
        }
        for ((child, child_context, next), weight) in children {
            count(|trips| trips.coverage_transitions += 1);
            let (child_top, child_placed) = self.cover(child, child_context, next)?;
            top = child_top
                .checked_mul(weight)
                .and_then(|n| top.checked_add(n))
                .context("the placement coverage count overflows")?;
            placed = child_placed
                .checked_mul(weight)
                .and_then(|n| placed.checked_add(n))
                .context("the placed device count overflows")?;
        }
        let totals = (top, placed);
        self.done.insert(state, CoverageAnswer { totals, claims });
        Ok(totals)
    }
}

/// What a placement is reached with: whether an ancestor or the part itself is a device, whether
/// one is covered by a rack placement or an absence, and the covered paths below the placement
/// that the terms above name.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Down {
    pub(super) device: bool,
    pub(super) covered: bool,
    pub(super) pending: Vec<String>,
    pub(super) frontier: Frontier,
}

/// The ranked owner publishes the first physical descendants through transparent scopes.
/// Below a physical node its own explicit hierarchy takes over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Frontier {
    #[default]
    Outside,
    Transparent,
    Device,
    Rack,
}

impl Down {
    pub(super) fn at_ranked_parent(
        &self,
        term: TermKey,
        ranked: &super::rack_hierarchy::RackHierarchy<'_>,
    ) -> bool {
        term == ranked.owner() || self.frontier == Frontier::Transparent
    }
}

/// A row key or node path made relative to the placement: `REL` alone is `""`, `REL/a/b` is
/// `a/b`.
pub(super) fn below(path: &str) -> String {
    path.strip_prefix(REL)
        .map_or(path, |rest| rest.trim_start_matches('/'))
        .to_owned()
}

pub(super) fn cover_keys(model: &Model, term: TermKey) -> Vec<String> {
    [Table::DeviceRackPlacements, Table::RackElevationAbsences]
        .into_iter()
        .flat_map(|table| model.rows_of(term, table).map(|(k, _)| below(k)))
        .collect()
}

pub(super) fn directly_covered(model: &Model, term: TermKey) -> bool {
    [Table::DeviceRackPlacements, Table::RackElevationAbsences]
        .into_iter()
        .any(|table| {
            model
                .rows_of(term, table)
                .any(|(key, _)| below(key).is_empty())
        })
}

/// The top-level and placed devices among the nodes the rows of `term` hold, reached with `down`.
fn local_cover(model: &Model, term: TermKey, down: &Down) -> (u128, u128) {
    let mut nodes: BTreeMap<String, (NodeKind, Option<String>)> = BTreeMap::new();
    for (_, row) in model.rows_of(term, Table::GraphHierarchy) {
        let Some(kind) = row
            .get("kind")
            .and_then(|k| serde_json::from_value::<NodeKind>(k.clone()).ok())
        else {
            continue;
        };
        let path = below(row["path"].as_str().unwrap_or_default());
        let parent = row["parent_path"].as_str().map(below);
        nodes.insert(path, (kind, parent));
    }
    let covered: HashSet<String> = cover_keys(model, term)
        .into_iter()
        .chain(down.pending.iter().cloned())
        .collect();
    let (mut top, mut placed) = (0u128, 0u128);
    for (path, (kind, parent)) in &nodes {
        if !kind.is_device() {
            continue;
        }
        let (mut device, mut cover) = (down.device, down.covered || covered.contains(path));
        let mut at = parent.clone();
        while let Some(p) = at {
            let Some((k, up)) = nodes.get(&p) else { break };
            device |= k.is_device();
            cover |= covered.contains(&p);
            at = up.clone();
        }
        if device {
            continue;
        }
        top += 1;
        placed += u128::from(cover);
    }
    (top, placed)
}

#[cfg(test)]
mod placement_coverage_tests {
    use super::*;
    use fabric_model::{
        normalized::Cell,
        variants::{CellRun, ContextEdge, Variant, VariantTable},
    };
    use serde_json::json;

    #[test]
    fn named_coverage_preserves_ambiguous_paths_and_overlapping_variant_runs() {
        let (device, wrapper, root, placed) = (TermKey(0), TermKey(1), TermKey(2), TermKey(3));
        let cell = |name: &str, child| Cell {
            name: name.into(),
            child,
            specification: None,
            original_module: String::new(),
            source: String::new(),
        };
        let variant = |ordinal, start, end| {
            let mut variant = Variant::new(
                device.0,
                Vec::new(),
                u128::from(end - start),
                vec![start],
                vec![ContextEdge {
                    parent_term: root.0,
                    parent_context: 0,
                    cells: CellRun { start, end },
                }],
            );
            variant.key.ordinal = ordinal;
            variant
        };
        let named = RowKey {
            term: root,
            table: Table::DeviceRackPlacements,
            key: format!("{REL}/branch/device"),
        };
        let mut model = Model {
            terms: [
                (device, "device", None),
                (wrapper, "wrapper", None),
                (root, "root", None),
                (placed, "device@1", Some(device)),
            ]
            .into_iter()
            .map(|(term, label, variant_of)| {
                (
                    term,
                    Term {
                        label: label.into(),
                        variant_of,
                        reason: None,
                    },
                )
            })
            .collect(),
            placements: Vec::new(),
            placement_counts: BTreeMap::new(),
            variant_contexts: BTreeMap::from([(placed, vec![1])]),
            contexts: VariantTable {
                terms: vec![vec![variant(1, 2, 5), variant(2, 4, 6)]],
            },
            context_overrides: Vec::new(),
            rows: BTreeMap::from([
                (named.clone(), json!({})),
                (
                    RowKey {
                        term: placed,
                        table: Table::RackElevationAbsences,
                        key: REL.to_string(),
                    },
                    json!({}),
                ),
            ]),
            cells: BTreeMap::from([
                (wrapper, vec![cell("device", device)]),
                (
                    root,
                    [
                        ("branch", wrapper),
                        ("branch/device", device),
                        ("branch/device", device),
                        ("free0", device),
                        ("free1", device),
                        ("free2", device),
                        ("free3", device),
                    ]
                    .into_iter()
                    .map(|(name, child)| cell(name, child))
                    .collect(),
                ),
            ]),
            placement_overrides: Vec::new(),
            root,
            root_facts: BTreeMap::new(),
            present: Default::default(),
            orders: BTreeMap::new(),
            components_indexed: false,
            ranks: BTreeMap::new(),
        };
        for term in [device, placed] {
            model.rows.insert(
                RowKey {
                    term,
                    table: Table::GraphHierarchy,
                    key: REL.to_string(),
                },
                json!({"path": REL.to_string(), "kind": NodeKind::Compute}),
            );
        }

        let verify = |model: &Model, expected: [u128; 7]| {
            // The explicit hierarchy rows count each device regardless of rank.
            let mut fold =
                PlacementFold::new(CoverageSource::Saved(model), model, &|_| Ok(false), None);
            let counts = fold.count().unwrap();
            assert_eq!(
                (counts.top_level_devices, counts.placed),
                (7, expected.iter().sum())
            );
            let down = Down::default();
            let uncovered: Vec<_> = expected
                .iter()
                .enumerate()
                .filter_map(|(ordinal, &placed)| (placed == 0).then_some(ordinal))
                .collect();
            assert_eq!(
                fold.unplaced_spans(root, 0, &down)
                    .unwrap()
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>(),
                uncovered
            );
            for (cell, placed) in expected.into_iter().enumerate() {
                let (term, context, down) = fold
                    .descend(root, 0, LocalCell(cell as u32), &down)
                    .unwrap();
                assert_eq!(
                    fold.cover(term, context, down).unwrap(),
                    (1, placed),
                    "cell {cell}"
                );
            }
        };
        verify(&model, [1, 1, 1, 1, 1, 0, 0]);

        let clause = model.rows.remove(&named).unwrap();
        verify(&model, [0, 0, 1, 1, 1, 0, 0]);

        model.rows.insert(named, clause);
        model.contexts.terms[device.0 as usize].swap(0, 1);
        verify(&model, [1, 1, 1, 1, 0, 0, 0]);
    }
}

/// The electrical checks over the term wiring. Reports are in flat checker order.
pub fn conductor_rows(
    cx: &BuildCx<'_>,
    model: &Model,
) -> Result<Vec<fabric_validate::CheckResult>> {
    let mut rows = super::power_budget::checks(cx, model)?;
    rows.extend(super::power_budget::mating_checks(cx, model)?);
    Ok(rows)
}

/// Types with a checked cable end that differs from its routed face.
pub(super) fn cable_mating_types(
    cx: &BuildCx<'_>,
    model: &Model,
    types: &BTreeMap<TermKey, Arc<CableTypeRow>>,
) -> Result<BTreeSet<TermKey>> {
    let mut candidates = BTreeSet::new();
    let catalog = cx.catalog()?;
    let faces: BTreeMap<(TermKey, u32), Option<String>> = model
        .rows
        .iter()
        .filter(|(k, _)| k.table == Table::Faces)
        .map(|(k, v)| {
            let pin = v.get("pin").and_then(Value::as_u64).unwrap_or(u64::MAX) as u32;
            let connector = v
                .get("connector")
                .and_then(Value::as_str)
                .map(str::to_owned);
            ((k.term, pin), connector)
        })
        .collect();
    let face = |term: TermKey, pin: u32| faces.get(&(term, pin)).cloned().flatten();
    for link in super::paths::shared_closed_flat(cx)?.keys() {
        let steps = &link.steps;
        for (i, step) in steps.iter().enumerate() {
            if !step.cable {
                continue;
            }
            let ty = types
                .get(&step.ty)
                .context("closed path cable has no CableTypes row")?;
            if ty.harness.is_some() {
                continue;
            }
            let before = match i.checked_sub(1).map(|j| steps[j]) {
                None => face(link.a.0, link.a.1),
                Some(prev) => face(prev.ty, prev.pin_out),
            };
            let after = match steps.get(i + 1) {
                None => face(link.b.0, link.b.1),
                Some(next) => face(next.ty, next.pin_in),
            };
            // Each end of a cable has its own connector (RT-ARCH-974); an end whose spelling
            // does not mate itself is recorded even where the face spells the same.
            let (Some(enters), Some(leaves)) = (
                ty.end_connector_of(step.pin_in),
                ty.end_connector_of(step.pin_out),
            ) else {
                candidates.insert(step.ty);
                continue;
            };
            let mates_itself = |own: &str| catalog.mates_itself(own);
            if before.as_deref() != Some(enters)
                || after.as_deref() != Some(leaves)
                || !mates_itself(enters)
                || !mates_itself(leaves)
            {
                candidates.insert(step.ty);
            }
        }
    }
    Ok(candidates)
}

// ---------------------------------------------------------------------------------------------
// The invariants

/// The invariant groups of `check_all_fabricdef_invariants`, in the flat order. The error is the
/// first violation, worded `[<invariant>] <message>` as the flat violation is displayed.
pub fn invariants(cx: &BuildCx<'_>, model: &Model) -> Result<Vec<(&'static str, Outcome)>> {
    let rows = invariant_rows(cx, model)?;
    match first_violation(&rows) {
        Some(words) => Err(anyhow!("{words}")),
        None => Ok(rows),
    }
}

/// The first violated row of `rows`, worded `[<invariant>] <message>`.
pub fn first_violation(rows: &[(&'static str, Outcome)]) -> Option<String> {
    rows.iter().find_map(|(name, outcome)| match outcome {
        Outcome::Violated(message) => Some(format!("[{name}] {message}")),
        _ => None,
    })
}

pub(super) fn panel_conservation_row(units: &Units) -> Result<(&'static str, Outcome)> {
    const NAME: &str = "E4:PanelPortConservation";
    for unit in &units.0 {
        let profiles = unit
            .fabric
            .connector_profiles()
            .context("failed to select the design's connector catalog")?;
        if let Err(message) =
            check_words::panel_port_conservation_of_panels(&unit.fabric.panels, &profiles)
        {
            return Ok((NAME, Outcome::Violated(message)));
        }
    }
    Ok((NAME, Outcome::Passed))
}

/// The rows of the invariants, in the flat order: a violation is the row's [`Outcome::Violated`]
/// and the rows after it are still decided, as the flat report lists every violated invariant
/// (RT-ARCH-966). The E2 words carry the exact count and no names: the names are the flat view's.
pub fn invariant_rows(cx: &BuildCx<'_>, model: &Model) -> Result<Vec<(&'static str, Outcome)>> {
    invariant_rows_with(cx, model, &root_units(cx, model)?, false)
}

/// [`invariant_rows`] over the units of [`root_units`].
pub fn invariant_rows_with(
    cx: &BuildCx<'_>,
    model: &Model,
    units: &Units,
    decided: bool,
) -> Result<Vec<(&'static str, Outcome)>> {
    let types = cable_types(model)?;
    let cells = cable_cells(cx, model, &types)?;
    let mut out: Vec<(&'static str, Outcome)> = Vec::new();
    // E1: a port holds one connection: `duplicate physical port use` is raised by the lowering.
    out.push(("E1:PortAllocationUnique", Outcome::Passed));
    // E2: every compute NIC is in a connection.
    let connections: u128 = super::paths::shared_closed_flat(cx)?.values().sum();
    let declared = declares_external_network(model, &cells);
    let missing = unconnected_nics(cx, model)?;
    out.push((
        "E2:NicCoverage",
        if declared && missing > 0 {
            Outcome::Violated(check_words::nics_not_connected(missing as usize, &[]))
        } else {
            Outcome::Passed
        },
    ));
    // E3: connector ids are `<cable path>/<end>`, distinct.
    out.push(("E3:ConnectorIdUnique", Outcome::Passed));
    // E4: each panel conserves its declared capacity (the panel rows of the units).
    out.push(panel_conservation_row(units)?);
    // E6: a native connection carries no mate key.
    out.push(("E6:MediumPreservation", Outcome::Passed));
    // E7: a design that declares a network has a connection.
    out.push((
        "E7:NonEmptyOutput",
        if declared
            && connections == 0
            && !any_row(model, Table::TopoLogicalLinks)
            && conductor_ends(cx, model)?.is_empty()
        {
            Outcome::Violated(check_words::NO_CONNECTIONS.to_owned())
        } else {
            Outcome::Passed
        },
    ));
    // E8: every connection has a length or a reason: the rows of the cable types decide it for
    // every connection of every placement (`whole_model_checks::cable_lengths`).
    out.push((
        "E8:CableLengthPositive",
        match decided
            .then_some(Ok(()))
            .unwrap_or_else(|| super::whole_model_checks::cable_lengths(cx, model))
        {
            Ok(()) => Outcome::Passed,
            Err(reason) => Outcome::Violated(format!("{reason:#}")),
        },
    ));
    // MK0 to MK6: a connector's mate key is its cable's path; a path whose text before its first
    // `-` is a no-match sentinel is MK0.
    match sentinel_cable(cx, &cells)? {
        Some((path, end)) => {
            let key = path.clone();
            out.push((
                "MK0:NoSentinelCables",
                Outcome::Violated(check_words::no_match_sentinel(
                    &format!("{path}/{end}"),
                    &key,
                )),
            ));
        }
        None => out.push(("MK0-MK6:MateKeyContract", Outcome::Passed)),
    }
    out.push(("R1:ThroughPanelLength", Outcome::Passed));
    out.push(("R2:DirectLength", Outcome::Passed));
    out.push(("R3:PanelCapacity", Outcome::Passed));
    out.push(("R4:PanelBalance", Outcome::Passed));
    out.push(("R5:RouteCompleteness", Outcome::Passed));
    Ok(out)
}

/// `FabricDef::declares_external_network` of the model.
fn declares_external_network(model: &Model, cells: &CableCells) -> bool {
    any_row(model, Table::Switches)
        || any_row(model, Table::Panels)
        || !cells.is_empty()
        || model
            .rows
            .iter()
            .filter(|(k, _)| k.table == Table::GraphHierarchy)
            .any(|(_, v)| {
                matches!(
                    v.get("kind").and_then(Value::as_str),
                    Some("switch" | "patch_panel" | "panel_frame")
                )
            })
}

/// The least cable path whose mate key is a no-match sentinel, with the name of its first end.
fn sentinel_cable(cx: &BuildCx<'_>, cells: &CableCells) -> Result<Option<(String, String)>> {
    let ids = cx.ids();
    let root = ids.root();
    let paths = ids.paths(root);
    let sentinel = check_words::is_no_match_mate_key;
    let own = cells
        .get(&root)
        .into_iter()
        .flatten()
        .filter(|(_, ty)| ty.harness.is_none())
        .map(|(cell, _)| paths.render(*cell))
        .filter(|path| sentinel(path));
    // The dash must precede the first slash unless the entire path is an
    // undashed sentinel. A qualified prefix qualifies every cable below it.
    let branches: Vec<_> = (0..ids.block(root).cells.len())
        .filter_map(|i| {
            let cell = LocalCell(i as u32);
            let prefix = paths.render(cell);
            (prefix.contains('-') && sentinel(&prefix)).then(|| (ids.child(root, cell), prefix))
        })
        .collect();
    let suffixes = (!branches.is_empty()).then(|| least_cable_suffixes(cx, cells, false, str::cmp));
    let below = branches.into_iter().filter_map(|(term, prefix)| {
        let suffix = suffixes.as_ref()?[term.0 as usize].as_deref()?;
        Some(join(&prefix, suffix))
    });
    let Some(path) = own.chain(below).min() else {
        return Ok(None);
    };
    // The first end of the cable's type: the connector of end 0.
    let end = cable_type_of(cx, cells, &path)?.and_then(|ty| {
        ty.ends
            .first()
            .map(|end| fabric_verilog::identity::escape(&end.name))
    });
    Ok(end.map(|end| (path, end)))
}

/// The type row of the plain cable at `path`.
pub(super) fn cable_type_of(
    cx: &BuildCx<'_>,
    cells: &CableCells,
    path: &str,
) -> Result<Option<Arc<CableTypeRow>>> {
    let Some(chain) = find_chain(cx, path)? else {
        return Ok(None);
    };
    Ok(chain.last().and_then(|(term, cell)| {
        cells
            .get(term)?
            .iter()
            .find(|(c, _)| c == cell)
            .map(|(_, t)| Arc::clone(t))
    }))
}

/// How many compute NIC ports are in no connection: the NIC ports of the design less the compute
/// ends of the closed links (a port holds at most one connection, so each end is a distinct port).
/// Number of compute NIC terminals without an external connection.
pub fn unconnected_nics(cx: &BuildCx<'_>, model: &Model) -> Result<u128> {
    let ids = cx.ids();
    // The NIC terminals of each computer type, by pin: from the rows of its computes.
    let mut nic_pins: BTreeMap<TermKey, BTreeSet<u32>> = BTreeMap::new();
    let mut total = 0u128;
    for term in ids.keys() {
        for (_, row) in model.rows_of(term, Table::Computes) {
            let path = row["path"].as_str().unwrap_or_default();
            // The type of the row's device: the term itself (its own row, path `REL`) or the cell
            // of the term that holds it.
            let device = if path == REL.to_string() {
                term
            } else {
                let name = path.strip_prefix(&format!("{REL}/")).unwrap_or(path);
                match (0..ids.block(term).cells.len())
                    .map(|i| LocalCell(i as u32))
                    .find(|c| ids.paths(term).render(*c) == name)
                {
                    Some(cell) => ids.child(term, cell),
                    None => continue,
                }
            };
            let ports = row["ports"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            total += ports.len() as u128 * ids.block(term).placements;
            for port in ports {
                let id = port["path"]
                    .as_str()
                    .and_then(|p| p.rsplit('/').next())
                    .unwrap_or_default();
                let face = model
                    .rows_of(device, Table::Faces)
                    .find(|(k, _)| fabric_verilog::identity::escape(k) == id || *k == id);
                if let Some((_, face)) = face {
                    if let Some(pin) = face.get("pin").and_then(Value::as_u64) {
                        nic_pins.entry(device).or_default().insert(pin as u32);
                    }
                }
            }
        }
    }
    let mut connected = 0u128;
    for (link, &n) in super::paths::shared_closed_flat(cx)?.iter() {
        for end in [link.a, link.b] {
            if nic_pins
                .get(&end.0)
                .is_some_and(|pins| pins.contains(&end.1))
            {
                connected += n;
            }
        }
    }
    // A conductor (a trace or a bus a tray or a board owns) joins its two terminals as a cable
    // does (RT-ARCH-992): a NIC terminal at one of its ends is in a connection. Each
    // conductor end counts once per placement of the term that holds the conductor.
    let mut counted: BTreeSet<(TermKey, TermKey, u32, String)> = BTreeSet::new();
    for conductor in conductor_ends(cx, model)? {
        for end in conductor.ends {
            let Some(device) = end.device else { continue };
            let Some(pin) = end.pin else { continue };
            if nic_pins
                .get(&device)
                .is_some_and(|pins| pins.contains(&pin))
                && counted.insert((conductor.term, device, pin, end.part))
            {
                connected += ids.block(conductor.term).placements;
            }
        }
    }
    Ok(total.saturating_sub(connected))
}

/// A two-ended conductor of a term's topology rows, the ends resolved to the types they meet.
struct TermConductor {
    /// The term that holds the topology row (the conductor is placed as often as it is).
    term: TermKey,
    ends: [TermConductorEnd; 2],
}

struct TermConductorEnd {
    /// The part's path below the owner of the topology row.
    part: String,
    /// The type of the part, when it is a cell the term (or the owner) holds.
    device: Option<TermKey>,
    /// The pin of the face that names the end's terminal, when the part's type has one.
    pin: Option<u32>,
}

/// The type the cell at `path` (cell names joined by `/`) below `from` is; `from` for an empty path.
fn descend_names(cx: &BuildCx<'_>, from: TermKey, path: &str) -> Option<TermKey> {
    let ids = cx.ids();
    let mut at = from;
    if path.is_empty() {
        return Some(at);
    }
    for name in path.split('/') {
        let cell = (0..ids.block(at).cells.len())
            .map(|i| LocalCell(i as u32))
            .find(|c| ids.paths(at).render(*c) == name)?;
        at = ids.child(at, cell);
    }
    Some(at)
}

/// Every two-ended conductor of the internal topologies of the model (RT-ARCH-992): the rows of
/// `Table::TopoInstances`, read as the flat model's `conductor_ends` reads the instances.
fn conductor_ends(cx: &BuildCx<'_>, model: &Model) -> Result<Vec<TermConductor>> {
    let ids = cx.ids();
    let mut out = Vec::new();
    for term in ids.keys() {
        for (_, row) in model.rows_of(term, Table::TopoInstances) {
            let instance: fabric_model::internal_topology::InternalTopologyInstance =
                serde_json::from_value(row.clone())
                    .context("a topology instance row of the model")?;
            let owner = instance.owner_path.as_str();
            let owner_rel = owner.strip_prefix(&format!("{REL}/")).unwrap_or("");
            let Some(owner_term) = descend_names(cx, term, owner_rel) else {
                continue;
            };
            for conductor in instance.conductor_ends() {
                let end = |(path, terminal): &(String, String)| {
                    let part = if path == owner {
                        String::new()
                    } else {
                        path.strip_prefix(&format!("{owner}/"))
                            .unwrap_or(path)
                            .to_owned()
                    };
                    let device = descend_names(cx, owner_term, &part);
                    let pin = device.and_then(|device| {
                        model
                            .rows_of(device, Table::Faces)
                            .find(|(k, _)| {
                                fabric_verilog::identity::escape(k) == *terminal
                                    || *k == terminal.as_str()
                            })
                            .and_then(|(_, face)| face.get("pin").and_then(Value::as_u64))
                            .map(|pin| pin as u32)
                    });
                    TermConductorEnd { part, device, pin }
                };
                out.push(TermConductor {
                    term,
                    ends: [end(&conductor.ends[0]), end(&conductor.ends[1])],
                });
            }
        }
    }
    Ok(out)
}
