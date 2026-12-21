//! The term oracle of the named-200MW halls (RT-ARCH-814 step 7c): the formulas of `Hs` checked
//! against the term model, with nothing expanded.
//!
//! The wiring is read by composing lane paths from the rows of the model (`wiring::lane_path` over
//! `routes::ModelSource`), the counts by summing rows over placements, the domains by
//! `ClaimSet::members`. Include as `#[path] mod terms;` after the formulas.
//!
//! Step 7y added `more_violations` (after `term_violations`): the unit functions (NVLink
//! incidences, GPU-owned boundaries, NVSwitch forwarding, computer facts, elevations, panel unit,
//! transceivers, optics, node kinds), the elevation rows, the rack frames, the distances between
//! the sampled NICs, the root report and the store round trip.
//!
//! Step 7z wired them to the production build: the four full-size tests of
//! `verilog_hyperscale_source.rs` build each design with `physical::build_archive` and run
//! `term_violations` and `more_violations` on the term model of the build (`on_terms`, here).
#![allow(dead_code, private_interfaces)]
use super::formulas::*;
use super::*;
use fabric_engine::build::{
    checks,
    routes::ModelSource,
    wiring::{self, Locator, Step},
    BuildCx,
};
use fabric_model::normalized::{Model, Table};
use serde_json::Value;

/// The term track on the project at `design`, as production runs it over the budget: the blocks,
/// the scoped constraints, `term_lower`. `f` reads the build context and the model.
pub fn on_terms<T>(
    design: &std::path::Path,
    f: impl FnOnce(&BuildCx<'_>, &Model) -> T,
) -> Result<T, String> {
    use fabric_engine::build::{self};
    let project = fabric_verilog::project::Project::load(design).map_err(|e| format!("{e:#}"))?;
    let (registry, _) = fabric_engine::verilog::read_specifications(&project)
        .map_err(|e| format!("specifications: {e:#}"))?;
    let mut elaborator = fabric_verilog::elaborate::Elaborator::default();
    elaborator.limits.timeout = std::time::Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    let mut blocks = elaborator
        .elaborate_blocks(&project, &BTreeMap::new())
        .map_err(|e| format!("elaborate_blocks: {e:#}"))?;
    // The saved row keys refer to numeric generate slots in new models. The
    // oracle below still evaluates the authored names and wiring independently.
    blocks
        .order_term_cells()
        .map_err(|e| format!("order_term_cells: {e:#}"))?;
    let scoped =
        build::scoped::evaluate(&project, &blocks).map_err(|e| format!("scoped: {e:#}"))?;
    let cx = BuildCx::new(&blocks, &registry)
        .map_err(|e| format!("{e:#}"))?
        .with_scoped(&scoped);
    let model = build::term_lower(&cx).map_err(|e| format!("term_lower: {e:#}"))?;
    Ok(f(&cx, &model))
}

/// The sum over the terms of `rows(term, table) x placements(term)`: the rows of the table of the
/// flat model, from the rows of the terms.
pub fn table_rows(model: &Model, table: Table) -> u128 {
    let mut per_term: BTreeMap<_, u128> = BTreeMap::new();
    for key in model.rows.keys().filter(|k| k.table == table) {
        *per_term.entry(key.term).or_default() += 1;
    }
    per_term
        .into_iter()
        .map(|(term, rows)| rows * model.placement_counts.get(&term).copied().unwrap_or(0))
        .sum()
}

fn text<'a>(row: &'a Value, field: &str) -> Option<&'a str> {
    row.get(field).and_then(Value::as_str)
}

/// The length of a cable placement in millimetres.
fn length_mm(cx: &BuildCx<'_>, cable: &[fabric_engine::build::LocalCell]) -> Result<u64, String> {
    let ids = cx.ids();
    let terms = wiring::terms_along(cx, ids.root(), cable);
    let map = cx
        .get::<wiring::CableMap>(*terms.last().expect("a cable"))
        .map_err(|e| format!("{e:#}"))?;
    let map = map.as_ref().as_ref().ok_or("a cable type has lane maps")?;
    let length = map
        .length
        .flatten()
        .ok_or("a cable without a length fact")?;
    Ok(length.nm() / 1_000_000)
}

/// T1: the counts of computers, switches, racks and panels, the radix of each switch kind.
fn counts(h: &Hs, model: &Model, bad: &mut Vec<String>) {
    let e = h.expected();
    for (table, want) in [
        (Table::Computes, e.computes),
        (Table::Switches, e.switches),
        (Table::Racks, e.racks),
        (Table::Panels, e.panels),
    ] {
        let got = table_rows(model, table);
        if got != want as u128 {
            bad.push(format!("{} {got} != {want}", table.name()));
        }
    }
    for (key, row) in model
        .rows
        .iter()
        .filter(|(k, _)| k.table == Table::Switches)
    {
        if model.placement_counts.get(&key.term).copied().unwrap_or(0) == 0 {
            continue;
        }
        let tier = text(row, "tier").unwrap_or("?");
        let ports = row.get("num_ports").and_then(Value::as_u64).unwrap_or(0) as usize;
        if !e.radix.contains(&(tier, ports)) {
            bad.push(format!("switch radix: {tier} with {ports} ports"));
        }
    }
    // The cables placed: three segments to each endpoint chain, one to each direct cable.
    let cables = table_rows(model, Table::Cables);
    let want = (3 * e.endpoints.len() + e.direct.len()) as u128;
    if cables != want {
        bad.push(format!("cable placements {cables} != {want}"));
    }
}

/// The terminal of `path` (`<part path>/<escaped terminal id>`), found without listing.
fn terminal(locator: &Locator<'_, '_>, path: &str) -> Result<wiring::Pinned, String> {
    let (owner, tail) = path.rsplit_once('/').ok_or("no terminal")?;
    let chain = locator.locate(owner).map_err(|e| format!("{e:#}"))?;
    locator.terminal(&chain, tail).map_err(|e| format!("{e:#}"))
}

/// T2 and T3: every endpoint chain and every direct cable.
fn wiring_checks(h: &Hs, cx: &BuildCx<'_>, model: &Model, bad: &mut Vec<String>) {
    let e = h.expected();
    let source = ModelSource::new(model, cx);
    let locator = Locator::new(cx);
    let root = cx.ids().root();
    let render = |p: &wiring::Pinned| wiring::render_terminal(cx, root, p).unwrap_or_default();
    let far_ok = |end: &End, got: &str| match end {
        End::Port(p) => p == got,
        End::Device(d) => device(got) == d,
    };
    let note = |bad: &mut Vec<String>, what: String| {
        if bad.len() < 64 {
            bad.push(what);
        }
    };
    for ep in &e.endpoints {
        let start = match terminal(&locator, &ep.nic) {
            Ok(s) => s,
            Err(why) => {
                note(bad, format!("{}: {why}", ep.nic));
                continue;
            }
        };
        let path = match wiring::lane_path(&source, &start) {
            Ok(Some(p)) => p,
            Ok(None) => {
                note(bad, format!("{} has no lane path", ep.nic));
                continue;
            }
            Err(why) => {
                note(bad, format!("{}: {why:#}", ep.nic));
                continue;
            }
        };
        let far = render(&path.end);
        if !far_ok(&ep.to, &far) {
            note(bad, format!("endpoint {} ends at {far}", ep.nic));
        }
        let cables: Vec<_> = path.cables().collect();
        if cables.len() != 3 {
            note(bad, format!("endpoint {} is not three segments", ep.nic));
        }
        let mut got = Vec::new();
        for cable in &cables {
            match length_mm(cx, cable) {
                Ok(mm) => got.push(mm),
                Err(why) => note(bad, format!("segment of {}: {why}", ep.nic)),
            }
        }
        got.sort();
        let mut want = ep.segments.to_vec();
        want.sort();
        if got != want {
            note(bad, format!("segments of {}: {got:?} != {want:?}", ep.nic));
        }
        // The faces the lane crosses, as the terminal spellings of every crossing.
        let faces: Vec<String> = path
            .steps
            .iter()
            .filter_map(|s| match s {
                Step::Crossing { panel, from, to } => Some([from, to].map(|pin| {
                    render(&wiring::Pinned {
                        chain: panel.clone(),
                        pin: *pin,
                    })
                })),
                Step::Segment { .. } => None,
            })
            .flatten()
            .collect();
        let crosses = |panel: &(String, usize)| {
            faces.iter().any(|f| {
                f.starts_with(&format!("{}/", panel.0))
                    && f[panel.0.len() + 1..].trim_start_matches(|c: char| c.is_alphabetic())
                        == panel.1.to_string()
            })
        };
        if let Some(p) = &ep.compute_face {
            if !crosses(p) {
                note(
                    bad,
                    format!("{} leaves the compute panel by the wrong face", ep.nic),
                );
            }
        }
        if let Some(p) = &ep.switch_face {
            if !crosses(p) {
                note(
                    bad,
                    format!("{} enters the switch panel by the wrong face", ep.nic),
                );
            }
        }
    }
    for c in &e.direct {
        let start = match terminal(&locator, &c.key) {
            Ok(s) => s,
            Err(why) => {
                note(bad, format!("{}: {why}", c.key));
                continue;
            }
        };
        match wiring::lane_path(&source, &start) {
            Ok(Some(p)) => {
                let far = render(&p.end);
                if !far_ok(&c.end, &far) {
                    note(bad, format!("cable {} ends at {far}", c.key));
                }
                let cables: Vec<_> = p.cables().collect();
                if cables.len() != 1 {
                    note(bad, format!("{} is not one segment", c.key));
                } else {
                    match length_mm(cx, cables[0]) {
                        Ok(mm) if mm == c.mm => {}
                        other => note(
                            bad,
                            format!("cable {} length {other:?}, not {}", c.key, c.mm),
                        ),
                    }
                }
            }
            Ok(None) => note(bad, format!("{} has no cable", c.key)),
            Err(why) => note(bad, format!("{}: {why:#}", c.key)),
        }
    }
}

/// T4: the reachability domains hold exactly the expected NICs, one domain to each plane.
fn domains(h: &Hs, cx: &BuildCx<'_>, bad: &mut Vec<String>) {
    let e = h.expected();
    let set = match cx
        .get::<fabric_engine::build::domains::Domains>(fabric_engine::build::constraints::Whole)
        .and_then(|set| set.claims_taking(cx, &|class| set.classes[class].count))
    {
        Ok(set) => set,
        Err(why) => {
            bad.push(format!("domains: {why:#}"));
            return;
        }
    };
    let mut got: BTreeSet<BTreeSet<String>> = BTreeSet::new();
    for index in 0..set.domains.len() {
        match set.members(index) {
            Ok(members) => {
                got.insert(members.into_iter().collect());
            }
            Err(why) => bad.push(format!("domain {}: {why:#}", set.domains[index].key)),
        }
    }
    let want: BTreeSet<BTreeSet<String>> = e.domains.iter().cloned().collect();
    if got != want || set.domains.len() != e.domains.len() {
        bad.push(format!(
            "reachability domains: {} domains with members differing from the {} planes' NICs",
            set.domains.len(),
            e.domains.len()
        ));
    }
    // The names follow the planes.
    for p in 0..h.nics {
        let name = format!("plane{p}");
        if !set
            .domains
            .iter()
            .any(|d| d.key.ends_with(&format!("%3A{name}")))
        {
            bad.push(format!("no reachability domain {name}"));
        }
    }
}

/// The panel unit of the endpoint panels and the plane ordinals of the planes (the part of the
/// inventory that distinguishes the intent from the structure).
fn inventory(h: &Hs, model: &Model, bad: &mut Vec<String>) {
    let panels = |term| {
        model
            .rows
            .iter()
            .filter(move |(k, _)| k.term == term && k.table == Table::Panels)
    };
    // The compute racks' panels: the placement of each, by the rows of its own term.
    let mut checked = 0u128;
    for term in model.terms.keys() {
        let count = model.placement_counts.get(term).copied().unwrap_or(0);
        if count == 0 {
            continue;
        }
        for (_, row) in panels(*term) {
            if !text(row, "panel_type").is_some_and(|t| t.contains("compute_panel")) {
                continue;
            }
            let placed = model
                .rows
                .iter()
                .find(|(k, _)| {
                    k.term == *term
                        && k.table == Table::DeviceRackPlacements
                        && k.key == "\u{1}/panel"
                })
                .and_then(|(_, r)| r.get("start_u").and_then(Value::as_u64))
                .map(|u| u as u32);
            if placed != h.panel_u {
                bad.push(format!(
                    "panel unit of the compute panel in {}: want {:?}, got {placed:?}",
                    model.terms[term].label, h.panel_u
                ));
            }
            checked += count;
        }
    }
    if checked != (h.rows * h.racks) as u128 {
        bad.push(format!(
            "compute panels placed {checked} != {}",
            h.rows * h.racks
        ));
    }
    // The spine planes: `planes[p]` of the hall carries its ordinal or none.
    let mut seen = BTreeSet::new();
    for (key, row) in model
        .rows
        .iter()
        .filter(|(k, _)| k.table == Table::GraphHierarchy)
    {
        let Some(path) = text(row, "path") else {
            continue;
        };
        let Some(p) = path
            .strip_prefix("\u{1}/planes[")
            .and_then(|r| r.strip_suffix("]/plane"))
            .and_then(|r| r.parse::<usize>().ok())
        else {
            continue;
        };
        if text(row, "kind") != Some("plane") {
            continue;
        }
        seen.insert(p);
        let ordinal = row.get("logical_plane_ordinal").and_then(Value::as_u64);
        let want = h.plane_ordinals.then_some(p as u64);
        if ordinal != want || model.placement_counts.get(&key.term) != Some(&1) {
            bad.push(format!(
                "plane ordinal of plane {p}: want {want:?}, got {ordinal:?}"
            ));
        }
    }
    if seen != (0..h.nics).collect() {
        bad.push(format!("plane scopes {seen:?}"));
    }
}

/// Every violation of the formulas of `h` found in the term model. Empty when it conforms.
pub fn term_violations(h: &Hs, cx: &BuildCx<'_>, model: &Model) -> Vec<String> {
    let mut bad = Vec::new();
    counts(h, model, &mut bad);
    wiring_checks(h, cx, model, &mut bad);
    domains(h, cx, &mut bad);
    inventory(h, model, &mut bad);
    bad
}

// ---------------------------------------------------------------------------------------------
// Step 7y: the assertions of the flat tests that the oracle above does not cover. Each is a
// function of the build context and the model (`(h, cx, model)`) returning its violations.

/// The module of a term label: `$paramod$<hash>\rt_hs200_row` and `$paramod\rt_hs200_row\PRODUCT=..`
/// are `rt_hs200_row`.
fn module_of(label: &str) -> &str {
    let parts: Vec<&str> = label.split('\\').collect();
    match parts.as_slice() {
        ["$paramod", module, _, ..] => module,
        _ => parts.last().copied().unwrap_or(label),
    }
}

/// The racks the units of a model cover, counted over the placements of each unit term.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UnitCoverage {
    pub units: usize,
    pub compute: u128,
    pub leaf: u128,
    pub spine: u128,
}

/// T5 and T6, on units. The flat functions of `support/hyperscale_200mw_flat.rs` run unchanged on
/// the `fabric` of the unit of each unit term, for the racks of the hall under the placement.
///
/// Two kinds of assertion, by what a unit holds (`Unit::context`, `Unit::content`):
/// - **content** (a function of the term alone), made once per unit term on the unit of its first
///   placement and multiplied by the placements: the NVLink incidences, the GPU-owned boundaries
///   and the NVSwitch forwarding of the compute racks, one transceiver per port, optics uniform
///   per device class (over all units together), the node kinds, the devices the unit holds, the
///   computer facts;
/// - **context** (what a placement above owns: elevations, rack units, the panel unit): a unit of
///   one placement says nothing of the others, and a unit at each of the 190 placements of a
///   full hall costs minutes (`Units::at` expands the rack each time). These are made per
///   placement from the model's own rows, by [`elevation_row_violations`]: every
///   `DeviceRackPlacements` row of the model is in a rack term and equals the formula, and no
///   placement override exists, so the rows of a term are those of each of its placements. The
///   unit of the first placement is checked as well (a cross-check of the rows against the
///   expansion).
///
/// The racks covered are accounted for: racks per unit times its placements, summed, is the
/// hall's racks by formula.
pub fn unit_violations(h: &Hs, cx: &BuildCx<'_>, model: &Model) -> (Vec<String>, UnitCoverage) {
    use fabric_engine::build::unit;
    let mut bad = Vec::new();
    let mut covered = UnitCoverage::default();
    let mut optics: BTreeMap<String, BTreeSet<Option<String>>> = BTreeMap::new();
    let terms = match unit::oracle_terms(cx, model, 16_384) {
        Ok(terms) => terms,
        Err(why) => return (vec![format!("unit terms: {why:#}")], covered),
    };
    let units = unit::Units::new(cx, model).unwrap();
    for term in terms {
        let label = model.terms[&term].label.clone();
        let paths = unit::placements_of(cx, model, term, usize::MAX).unwrap();
        let Some(first) = paths.first() else {
            bad.push(format!("{label} has no placement"));
            continue;
        };
        let u = match units.at(term, first) {
            Ok(u) => u,
            Err(why) => {
                bad.push(format!("unit of {label} at {first}: {why:#}"));
                continue;
            }
        };
        let racks = Racks::under(h, &u.at);
        let f = &u.fabric;
        let placements = paths.len() as u128;
        covered.units += 1;
        covered.compute += racks.compute.len() as u128 * placements;
        covered.leaf += racks.leaf.len() as u128 * placements;
        covered.spine += racks.spine.len() as u128 * placements;
        if f.computes.len() != racks.compute.len() * TRAYS
            || f.switches.len()
                != racks.compute.len() * TRAYS + racks.leaf.len() + racks.spine.len()
        {
            bad.push(format!(
                "the unit of {label} at {} holds {} computers and {} switches for {} racks",
                u.at,
                f.computes.len(),
                f.switches.len(),
                racks.len()
            ));
        }
        if !racks.compute.is_empty() {
            bad.extend(nvlink_violations_over(f, h, &racks.compute));
        }
        bad.extend(compute_inventory(f, h, &racks.compute));
        bad.extend(switch_elevations(f, h, &racks.leaf, &racks.spine));
        bad.extend(bound_transceiver_violations(f));
        for (class, catalogs) in optics_classes(f) {
            optics.entry(class).or_default().extend(catalogs);
        }
        bad.extend(hierarchy_violations(f));
    }
    bad.extend(optics_violations(&optics));
    for (what, got, want) in [
        ("compute", covered.compute, h.rows * h.racks),
        ("leaf", covered.leaf, h.rows * h.nics * h.leaf_racks),
        ("spine", covered.spine, h.nics * h.spines),
    ] {
        if got != want as u128 {
            bad.push(format!("the units cover {got} {what} racks, not {want}"));
        }
    }
    // The NVLink obligations of the whole design are all discharged: 811,008 for the full hall.
    match checks::term_checks(cx) {
        Ok(state) => {
            if let Err(why) = checks::require_complete(&state) {
                bad.push(format!("{why:#}"));
            }
            let want = (h.rows * h.racks * TRAYS * GPUS * LINKS_PER_GPU) as u64;
            if state.nvlink_coverage != (checks::CheckState::Discharged { obligations: want }) {
                bad.push(format!(
                    "NVLink coverage {:?}, not {want} obligations discharged",
                    state.nvlink_coverage
                ));
            }
        }
        Err(why) => bad.push(format!("term checks: {why:#}")),
    }
    (bad, covered)
}

fn digits(key: &str) -> Vec<usize> {
    key.split('[')
        .skip(1)
        .filter_map(|s| s.split(']').next()?.parse().ok())
        .collect()
}

/// The authored elevations (the rack units of `RT_RACK_U`), from the `DeviceRackPlacements` rows
/// of each rack term: they are the term's own rows, so they hold at every placement of the term
/// when no override changes one (`model.listed_overrides()` names none for a rack's devices).
/// The rows of a compute rack are the eight computers at U48-t, the eight NVSwitch trays at U40-s
/// and the panel at the authored unit (none when the design leaves it unknown); of a leaf rack
/// the leaf at U46 and the panel at U47; of a spine rack the spine at U48.
pub fn elevation_row_violations(h: &Hs, model: &Model) -> Vec<String> {
    let mut bad = Vec::new();
    let mut terms_of: BTreeMap<&str, u128> = BTreeMap::new();
    for (term, info) in &model.terms {
        let module = module_of(&info.label);
        let rows: BTreeMap<&str, u64> = model
            .rows
            .iter()
            .filter(|(k, _)| k.term == *term && k.table == Table::DeviceRackPlacements)
            .map(|(k, v)| {
                (
                    k.key.rsplit('\u{1}').next().unwrap_or(""),
                    v.get("start_u").and_then(Value::as_u64).unwrap_or(u64::MAX),
                )
            })
            .collect();
        let want: BTreeMap<String, u64> = match module {
            "rt_hs200_compute_rack" => {
                let mut want = BTreeMap::new();
                for t in 0..TRAYS {
                    want.insert(format!("/computers[{t}]/unit"), 48 - t as u64);
                    want.insert(format!("/trays[{t}]/unit"), 40 - t as u64);
                }
                if let Some(u) = h.panel_u {
                    want.insert("/panel".to_owned(), u64::from(u));
                }
                want
            }
            "rt_hs200_leaf_rack" => [("/leaf".to_owned(), 46), ("/panel".to_owned(), 47)].into(),
            "rt_hs200_spine_rack" => [("/spine".to_owned(), 48)].into(),
            _ => {
                if !rows.is_empty() {
                    bad.push(format!("rack placement rows in {}", info.label));
                }
                continue;
            }
        };
        let got: BTreeMap<String, u64> = rows.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect();
        if got != want {
            bad.push(format!("elevations of {module}: {got:?}, not {want:?}"));
        }
        *terms_of.entry(module).or_default() +=
            model.placement_counts.get(term).copied().unwrap_or(0);
    }
    // Every rack of the hall has such a term at each of its placements.
    for (module, want) in [
        ("rt_hs200_compute_rack", h.rows * h.racks),
        ("rt_hs200_leaf_rack", h.rows * h.nics * h.leaf_racks),
        ("rt_hs200_spine_rack", h.nics * h.spines),
    ] {
        let got = terms_of.get(module).copied().unwrap_or(0);
        if got != want as u128 {
            bad.push(format!("{got} placements of {module}, not {want}"));
        }
    }
    if let Some(over) = model.listed_overrides().unwrap().first() {
        bad.push(format!(
            "a placement override at {}: the rows of a term differ between its placements",
            over.placement
        ));
    }
    bad
}

/// Rack positions at the authored pitch, from the `PlacementFrames` rows: a rack `k` of a row at
/// `k*600` mm, a leaf rack `(racks + p*leaf_racks + l)*600` mm, a spine `s*600` mm along x; a row
/// `r*2400` mm and a spine row `(rows + p)*2400` mm along z; no rotation. Row by row, by the
/// module of the row's term and the indices of its key, with the rows per module by formula (the
/// rows of one placement times the placements of the module) and the racks' absolute positions
/// composed from the frames of the hall and of the row (`position_3d` of the flat rack).
pub fn frame_violations(h: &Hs, model: &Model) -> Vec<String> {
    let mut bad = Vec::new();
    let mut found: BTreeMap<&str, BTreeMap<String, [i64; 3]>> = BTreeMap::new();
    let mut at: BTreeMap<(&str, String), BTreeSet<[i64; 3]>> = BTreeMap::new();
    for (row, value) in model
        .rows
        .iter()
        .filter(|(r, _)| r.table == Table::PlacementFrames)
    {
        let module = module_of(&model.terms[&row.term].label);
        let key = row.key.rsplit('\u{1}').next().unwrap_or("").to_owned();
        let d = digits(&key);
        let offset: Vec<i64> = value["offset_mm"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default();
        let turn = value
            .get("rotation_udeg")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let want: Option<[i64; 3]> = match (module, key.as_str()) {
            ("rt_hs200_row", k) if k.starts_with("/racks[") && d.len() == 1 => {
                Some([d[0] as i64 * 600, 0, 0])
            }
            ("rt_hs200_row", k) if k.starts_with("/leaf_planes[") && d.len() == 2 => {
                Some([(h.racks + d[0] * h.leaf_racks + d[1]) as i64 * 600, 0, 0])
            }
            ("rt_hs200_hall", k) if k.starts_with("/rows[") && d.len() == 1 => {
                Some([0, 0, d[0] as i64 * 2400])
            }
            ("rt_hs200_hall", k) if k.starts_with("/planes[") && d.len() == 1 => {
                Some([0, 0, (h.rows + d[0]) as i64 * 2400])
            }
            ("rt_hs200_spine_row", k) if k.starts_with("/racks[") && d.len() == 1 => {
                Some([d[0] as i64 * 600, 0, 0])
            }
            _ => None,
        };
        let Some(want) = want else {
            bad.push(format!(
                "a frame row of {module} that no formula covers: {key}"
            ));
            continue;
        };
        if offset != want || turn != 0 {
            bad.push(format!(
                "frame {module} {key}: offset {offset:?} turn {turn}, not {want:?}"
            ));
        }
        if let Ok(o) = <[i64; 3]>::try_from(offset) {
            found.entry(module).or_default().insert(key.clone(), o);
            at.entry((module, key)).or_default().insert(o);
        }
    }
    // The rows of one placement of each module, and its placements, by formula.
    let row_keys: BTreeSet<String> = (0..h.racks)
        .map(|k| format!("/racks[{k}]/unit"))
        .chain((0..h.nics).flat_map(|p| {
            (0..h.leaf_racks).map(move |l| format!("/leaf_planes[{p}]/plane/leaf_racks[{l}]/unit"))
        }))
        .collect();
    let hall_keys: BTreeSet<String> = (0..h.rows)
        .map(|r| format!("/rows[{r}]/row"))
        .chain((0..h.nics).map(|p| format!("/planes[{p}]/plane/spine_row")))
        .collect();
    let spine_keys: BTreeSet<String> = (0..h.spines).map(|s| format!("/racks[{s}]/unit")).collect();
    let mut total = 0u128;
    for (module, keys, placements) in [
        ("rt_hs200_row", &row_keys, h.rows),
        ("rt_hs200_hall", &hall_keys, 1),
        ("rt_hs200_spine_row", &spine_keys, h.nics),
    ] {
        let mut per_term = 0usize;
        let mut count = 0u128;
        for (term, info) in &model.terms {
            if module_of(&info.label) != module {
                continue;
            }
            let rows: BTreeSet<String> = model
                .rows
                .keys()
                .filter(|k| k.term == *term && k.table == Table::PlacementFrames)
                .map(|k| k.key.rsplit('\u{1}').next().unwrap_or("").to_owned())
                .collect();
            if &rows != keys {
                bad.push(format!(
                    "{module}: {} frame rows, not the {} of the formula",
                    rows.len(),
                    keys.len()
                ));
            }
            per_term += 1;
            count += model.placement_counts.get(term).copied().unwrap_or(0);
        }
        if count != placements as u128 || per_term == 0 {
            bad.push(format!(
                "{module}: {count} placements in {per_term} terms, not {placements}"
            ));
        }
        total += keys.len() as u128 * placements as u128;
    }
    let got = table_rows(model, Table::PlacementFrames);
    if got != total {
        bad.push(format!("frame rows {got} != {total}"));
    }
    // The absolute position of every rack: the hall's frame of its row plus the row's frame of the
    // rack (the flat rack's `position_3d`, which a unit does not hold).
    let one = |module: &'static str, key: String| -> Option<[i64; 3]> {
        let set = at.get(&(module, key))?;
        (set.len() == 1).then(|| *set.iter().next().expect("one"))
    };
    let sum = |a: [i64; 3], b: [i64; 3]| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
    let mut check = |what: String, got: Option<[i64; 3]>, want: [i64; 3]| {
        if got != Some(want) {
            bad.push(format!("position of {what}: {got:?}, not {want:?}"));
        }
    };
    for r in 0..h.rows {
        let row = one("rt_hs200_hall", format!("/rows[{r}]/row"));
        for k in 0..h.racks {
            let rack = one("rt_hs200_row", format!("/racks[{k}]/unit"));
            check(
                h.rack(r, k),
                row.zip(rack).map(|(a, b)| sum(a, b)),
                [k as i64 * 600, 0, r as i64 * 2400],
            );
        }
        for p in 0..h.nics {
            for l in 0..h.leaf_racks {
                let rack = one(
                    "rt_hs200_row",
                    format!("/leaf_planes[{p}]/plane/leaf_racks[{l}]/unit"),
                );
                check(
                    h.leaf_rack(r, p, l),
                    row.zip(rack).map(|(a, b)| sum(a, b)),
                    [
                        (h.racks + p * h.leaf_racks + l) as i64 * 600,
                        0,
                        r as i64 * 2400,
                    ],
                );
            }
        }
    }
    for p in 0..h.nics {
        let row = one("rt_hs200_hall", format!("/planes[{p}]/plane/spine_row"));
        for s in 0..h.spines {
            let rack = one("rt_hs200_spine_row", format!("/racks[{s}]/unit"));
            check(
                h.spine_rack(p, s),
                row.zip(rack).map(|(a, b)| sum(a, b)),
                [s as i64 * 600, 0, (h.rows + p) as i64 * 2400],
            );
        }
    }
    bad
}

/// The distances between the sampled NICs from the hop skeleton. The flat test lowers the graph
/// and compares the distances between the sampled NIC ports with the hops over the formula graph
/// (`graph_violations`: the same reachability, one distance per hop count, the distances an
/// affine function of the hops). Here the distance in the lowered graph between two NICs is
/// composed: the hop length of the chain of each NIC to its anchor hub (its terminal group in the
/// skeleton of its plane's domain, found by the position of the NIC in the domain's members), the
/// shortest hop length between the two anchors over the hub-to-hub edge classes (every component,
/// the hubs by global site), and the second chain. The formula hops, the sample and the
/// comparison are the flat test's own.
pub fn composed_distance_violations(h: &Hs, cx: &BuildCx<'_>) -> Vec<String> {
    use fabric_engine::build::{constraints::Whole, domains::Domains, skeleton::SkeletonAll};
    use std::cmp::Reverse;
    use std::collections::{BinaryHeap, HashMap};
    let e = h.expected();
    let mut edges: Vec<(String, String)> = Vec::new();
    for c in &e.direct {
        let other = match &c.end {
            End::Port(p) => device(p).to_owned(),
            End::Device(d) => d.clone(),
        };
        edges.push((device(&c.key).to_owned(), other));
    }
    for ep in &e.endpoints {
        edges.push((
            ep.nic.clone(),
            match &ep.to {
                End::Port(p) => device(p).to_owned(),
                End::Device(d) => d.clone(),
            },
        ));
    }
    let hops = device_hops(&e.sample, &edges);
    let skeleton = match cx.get::<SkeletonAll>(Whole) {
        Ok(s) => s,
        Err(why) => return vec![format!("skeleton: {why:#}")],
    };
    if let Some(why) = &skeleton.unsupported {
        return vec![format!("the skeleton is unsupported: {why}")];
    }
    let domains = match cx
        .get::<Domains>(Whole)
        .and_then(|set| set.claims_taking(cx, &|class| set.classes[class].count))
    {
        Ok(d) => d,
        Err(why) => return vec![format!("domains: {why:#}")],
    };
    let mut bad = Vec::new();
    // The hubs by global site, the edge classes between them.
    let mut adjacent: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
    for component in &skeleton.components {
        for class in &component.edges {
            let (a, b) = (
                component.hubs[class.lo as usize],
                component.hubs[class.hi as usize],
            );
            adjacent.entry(a).or_default().push((b, class.hops));
            adjacent.entry(b).or_default().push((a, class.hops));
        }
    }
    // Each sampled NIC: its anchor's site and the hop length of its chain.
    let mut anchors: Vec<Option<(u32, u32)>> = Vec::new();
    for nic in &e.sample {
        let plane = nic
            .rsplit_once("/nic")
            .and_then(|(_, p)| p.parse::<usize>().ok());
        let domain = plane.and_then(|p| {
            domains
                .domains
                .iter()
                .position(|d| d.key.ends_with(&format!("%3Aplane{p}")))
        });
        let found = (|| {
            let domain = domain?;
            let position = u64::try_from(domains.position(domain, nic).ok()??).ok()?;
            let component = skeleton.components.iter().find(|c| c.domain == domain)?;
            let group = component.groups.iter().find(|g| {
                g.intervals
                    .iter()
                    .any(|&(lo, hi)| lo <= position && position <= hi)
            })?;
            Some((component.hubs[group.anchor as usize], group.hops))
        })();
        if found.is_none() {
            bad.push(format!("{nic} is in no terminal group of the skeleton"));
        }
        anchors.push(found);
    }
    if !bad.is_empty() {
        return bad;
    }
    let anchors: Vec<(u32, u32)> = anchors.into_iter().map(|a| a.expect("checked")).collect();
    let mut dist = vec![vec![u32::MAX; anchors.len()]; anchors.len()];
    for (i, (from, hi)) in anchors.iter().enumerate() {
        // Dijkstra over the hubs, by hop length.
        let mut best: HashMap<u32, u32> = HashMap::from([(*from, 0)]);
        let mut queue = BinaryHeap::from([Reverse((0u32, *from))]);
        while let Some(Reverse((d, site))) = queue.pop() {
            if best.get(&site).is_some_and(|&b| b < d) {
                continue;
            }
            for &(next, hops) in adjacent.get(&site).into_iter().flatten() {
                let nd = d + hops;
                if best.get(&next).is_none_or(|&b| nd < b) {
                    best.insert(next, nd);
                    queue.push(Reverse((nd, next)));
                }
            }
        }
        for (j, (to, hj)) in anchors.iter().enumerate() {
            if i != j {
                if let Some(d) = best.get(to) {
                    dist[i][j] = hi + d + hj;
                }
            }
        }
    }
    bad.extend(distance_fit_violations(e.sample.len(), &hops, &dist));
    bad
}

/// `validate_materialized`: the root report. Every obligation is `Passed` or `NotApplicable`. The
/// root report of `root_checks` still refuses two obligations that the ladder decides by the calls
/// that replace them and then sets to `Passed` (`uncomposed.rs`, `lower_root`): `cable-lengths` is
/// decided here by `whole_model_checks::cable_lengths`, and `reachability-domains` by the composed
/// `Domains` fact (its members are asserted in full by T4). The full-size tests assert the archive
/// check report (`SourceReport.report`), where no obligation is refused. Any other refusal is a
/// violation.
pub fn root_violations(cx: &BuildCx<'_>, model: &Model) -> Vec<String> {
    use fabric_engine::build::{
        constraints::Whole, domains::Domains, outcome::Outcome, root_checks, whole_model_checks,
    };
    let report = match root_checks::root_obligations(cx, model) {
        Ok(report) => report,
        Err(why) => return vec![format!("root obligations: {why:#}")],
    };
    let mut bad = Vec::new();
    for (name, outcome) in &report.obligations {
        let Outcome::Refused { check, step } = outcome else {
            continue;
        };
        match *name {
            "cable-lengths" => {
                if let Err(why) = whole_model_checks::cable_lengths(cx, model) {
                    bad.push(format!("cable lengths: {why:#}"));
                }
            }
            "reachability-domains" => match cx.get::<Domains>(Whole) {
                Ok(set) if !set.is_empty() => {}
                Ok(_) => bad.push("no reachability domain".to_owned()),
                Err(why) => bad.push(format!("reachability domains: {why:#}")),
            },
            _ => bad.push(format!("root obligation {name} refused: {check} ({step})")),
        }
    }
    bad
}

/// Every step-7y assertion on one design, by name: what the flat tests assert beyond T1 to T4.
pub fn more_violations(
    h: &Hs,
    cx: &BuildCx<'_>,
    model: &Model,
) -> Vec<(&'static str, Vec<String>)> {
    vec![
        ("units", unit_violations(h, cx, model).0),
        ("elevations", elevation_row_violations(h, model)),
        ("frames", frame_violations(h, model)),
        ("distances", composed_distance_violations(h, cx)),
        ("root", root_violations(cx, model)),
    ]
}
