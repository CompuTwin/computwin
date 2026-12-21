#![cfg(feature = "verilog")]
//! RT-ARCH-124: aggregate-bandwidth and hop/domain validators accept
//! explicitly permitted port-pool pins.
//!
//! Each case is compared with an independent exhaustive oracle written here.
//! It enumerates every injective pool assignment, applies the authored hard
//! obligations with exact integer port arithmetic (or the authored hop
//! domain), and ranks feasible assignments by ordered objectives and the
//! canonical `(owner, interface, position)` slot order. It does not call the
//! engine's matching, bandwidth or graph code.
use fabric_engine::verilog_resolution::ResolutionFailure;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const G: u64 = 1_000_000_000;

fn mode(id: &str, rate: Option<u64>) -> Value {
    match rate {
        Some(rate) => {
            json!({"id":id,"protocol":"ethernet","rate_bps":{"literal":rate},"lanes":{"literal":1}})
        }
        None => json!({"id":id,"protocol":"ethernet","lanes":{"literal":1}}),
    }
}

fn write_project(
    hdl: &str,
    specifications: &Value,
    script: &str,
    objectives: &[&str],
) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("design.v"), hdl).unwrap();
    fs::write(
        dir.path().join("devices.json"),
        serde_json::to_vec_pretty(specifications).unwrap(),
    )
    .unwrap();
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    let manifest = json!({
        "format":"computwin.design.v1","top":"design","sources":["design.v"],
        "include_dirs":[],"library_dirs":[],"defines":{},
        "specifications":["devices.json"],"constraints":["constraints.tcl"],
        "parameters":{},"parameter_domains":{},"objectives":objectives,
        // Authored budgets keep these exhaustive oracles about semantics, not
        // host load: under 48 concurrent test processes the default 2 s Tcl
        // wall time was exceeded once (2001 ms), which the engine correctly
        // reported as a resource limit. A budget admits work, never facts.
        "resource_budgets":{"constraint_seconds":120,"elaboration_seconds":300}
    });
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    dir
}

#[derive(Debug)]
struct ResolvedPoolModel {
    archive: tempfile::TempDir,
    seal: fabric_engine::model_store::Seal,
    fabric: fabric_model::FabricDef,
    resolution: fabric_engine::verilog_resolution::ResolutionEvidence,
    bandwidth_constraints: fabric_engine::verilog_bandwidth::BandwidthConstraints,
    hop_pins: BTreeMap<String, String>,
    link_configurations: BTreeMap<String, fabric_engine::verilog_constraints::ConfiguredCable>,
}

fn placed_bandwidth_from_stored(
    stored: &fabric_engine::model_store::StoredModel,
) -> fabric_engine::verilog_bandwidth::BandwidthConstraints {
    use fabric_model::normalized::TermKey;
    use fabric_verilog::identity::{cell_segments, HierarchyPath};

    let mut out = fabric_engine::verilog_bandwidth::BandwidthConstraints::default();
    let Some(val) =
        fabric_engine::term_graph::producer_fact(stored, "bandwidth_constraints").unwrap()
    else {
        return out;
    };
    let Some(items) = val.as_array() else {
        return serde_json::from_value(val).unwrap();
    };
    let join_path = |prefix: &str, rel: &str| {
        if prefix.is_empty() {
            rel.to_owned()
        } else if rel.is_empty() {
            prefix.to_owned()
        } else {
            format!("{prefix}/{rel}")
        }
    };
    for item in items {
        let owner = TermKey(item["term"].as_u64().unwrap() as u32);
        let capture: fabric_engine::build::bandwidth::Capture =
            serde_json::from_value(item["fact"].clone()).unwrap();
        for ordinal in 0u128.. {
            let Some(path) = stored.model.family_path_at(owner, ordinal).unwrap() else {
                break;
            };
            let mut prefix = HierarchyPath::default();
            let mut term = stored.model.root;
            for index in stored.model.chain_of_path(&path).unwrap() {
                let cell = &stored.model.cells_of(term)[index as usize];
                prefix.0.extend(cell_segments(&cell.name).unwrap());
                term = cell.child;
            }
            for (sel, scope) in &capture.membership.scopes {
                out.scopes
                    .insert(join_path(&path, sel), prefix.joined(&scope.0));
            }
            for (sel, pin) in &capture.membership.pins {
                let mut placed = pin.clone();
                placed.owner = prefix.joined(&pin.owner.0);
                out.pins.insert(join_path(&path, sel), placed);
            }
            for (sel, cell) in &capture.membership.cells {
                let mut placed = cell.clone();
                placed.pins = cell.pins.iter().map(|p| join_path(&path, p)).collect();
                out.cells.insert(join_path(&path, sel), placed);
            }
        }
    }
    if !out.cells.is_empty() {
        out.encoding = Some(fabric_engine::verilog_bandwidth::MEMBERSHIP_ENCODING.to_owned());
    }
    out
}

fn cable_configs_from_stored(
    stored: &fabric_engine::model_store::StoredModel,
) -> BTreeMap<String, fabric_engine::verilog_constraints::ConfiguredCable> {
    use fabric_model::normalized::{RowKey, Table};
    #[derive(serde::Deserialize, Default)]
    struct Choices {
        #[serde(default)]
        regions: Vec<Region>,
    }
    #[derive(serde::Deserialize)]
    struct Region {
        cable_type: u32,
        axes: Vec<u64>,
        path: Vec<(i64, Vec<i64>)>,
        mode: String,
    }

    let matches_coords = |axes: &[u64], path: &[(i64, Vec<i64>)], suffix: &[u32]| -> bool {
        if path.len() != suffix.len() {
            return false;
        }
        fn check(
            dim: usize,
            axes: &[u64],
            coords: &mut Vec<i64>,
            path: &[(i64, Vec<i64>)],
            suffix: &[u32],
        ) -> bool {
            if dim == axes.len() {
                return path.iter().zip(suffix).all(|((base, coef), &actual)| {
                    let expected: i64 = *base
                        + coef
                            .iter()
                            .zip(coords.iter())
                            .map(|(a, b)| a * b)
                            .sum::<i64>();
                    expected == i64::from(actual)
                });
            }
            for v in 0..axes[dim] {
                coords.push(v as i64);
                let hit = check(dim + 1, axes, coords, path, suffix);
                coords.pop();
                if hit {
                    return true;
                }
            }
            false
        }
        check(0, axes, &mut Vec::new(), path, suffix)
    };

    let mut out = BTreeMap::new();
    let model = &stored.model;
    for (path, binding_id) in stored.component_tables().unwrap().components {
        let binding = &stored.bindings.bindings[&binding_id];
        let spec = &stored.bindings.specifications[binding["specification_id"].as_str().unwrap()];
        if spec["kind"].as_str() != Some("cable") {
            continue;
        }
        let chain_indices = model.chain_of_path(&path).unwrap();
        let mut owners = Vec::with_capacity(chain_indices.len());
        let mut cur = model.root;
        for &idx in &chain_indices {
            owners.push(cur);
            cur = model.cells_of(cur)[idx as usize].child;
        }
        let ty = cur;
        let base_ty = model.terms[&ty].variant_of.unwrap_or(ty);
        let mut found: Option<String> = None;
        for (depth, &owner) in owners.iter().enumerate() {
            if let Some(text) = stored
                .graph
                .term_fact(i64::from(owner.0), "cable_mode_choices")
            {
                let choices: Choices = serde_json::from_str(text).unwrap();
                for r in choices
                    .regions
                    .iter()
                    .filter(|r| r.cable_type == ty.0 || r.cable_type == base_ty.0)
                {
                    if matches_coords(&r.axes, &r.path, &chain_indices[depth..]) {
                        found = Some(r.mode.clone());
                    }
                }
            }
        }
        let fixed = stored
            .graph
            .term_fact(
                i64::from(ty.0),
                fabric_engine::model_store::physical::OPERATING_MODE,
            )
            .or_else(|| {
                stored.graph.term_fact(
                    i64::from(base_ty.0),
                    fabric_engine::model_store::physical::OPERATING_MODE,
                )
            })
            .map(|t| serde_json::from_str::<String>(t).unwrap());
        let modes_obj = binding["modes"].as_object().unwrap();
        let single = (modes_obj.len() == 1).then(|| modes_obj.keys().next().unwrap().clone());
        let mode = found.or(fixed).or(single).expect("selected cable mode");
        let rate_bps = modes_obj[&mode]["rate_bps"].as_u64();
        let length_nm = model
            .rows
            .get(&RowKey {
                term: base_ty,
                table: Table::CableTypes,
                key: String::new(),
            })
            .and_then(|r| r["length_nm"].as_u64());
        out.insert(
            path,
            fabric_engine::verilog_constraints::ConfiguredCable {
                mode,
                rate_bps,
                length_nm,
            },
        );
    }
    out
}

fn hop_pins_from_db(db: &rusqlite::Connection) -> BTreeMap<String, String> {
    let mut pins = BTreeMap::new();
    let Ok(top) = db.query_row("select top from snapshot", [], |r| r.get::<_, String>(0)) else {
        return pins;
    };
    let mut stmt = db
        .prepare(include_str!("../../../physical/engine/physical_port.sql"))
        .unwrap();
    for slot in HOP_SLOTS {
        let (parent, pin) = slot.rsplit_once('/').unwrap();
        if let Ok(Some(terminal)) = stmt.query_row(rusqlite::params![top, parent, pin], |r| {
            r.get::<_, Option<String>>(1)
        }) {
            pins.insert(slot.to_owned(), terminal);
        }
    }
    pins
}

fn resolve(dir: &Path) -> anyhow::Result<ResolvedPoolModel> {
    let entry = dir.join("design.v");
    let archive = tempfile::tempdir()?;
    let built = fabric_engine::model_store::physical::build_archive(
        &entry,
        archive.path(),
        Default::default(),
        false,
    )?;
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path())?;
    let stored = fabric_engine::model_store::physical::load_primary(&db)?;
    let resolution: fabric_engine::verilog_resolution::ResolutionEvidence = serde_json::from_value(
        fabric_engine::term_graph::producer_fact(&stored, "resolution")?
            .expect("resolution evidence"),
    )?;
    let bandwidth_constraints = placed_bandwidth_from_stored(&stored);
    let hop_pins = hop_pins_from_db(&db);
    let link_configurations = cable_configs_from_stored(&stored);
    let fabric = stored.fabric()?;
    Ok(ResolvedPoolModel {
        archive,
        seal: built.seal,
        fabric,
        resolution,
        bandwidth_constraints,
        hop_pins,
        link_configurations,
    })
}

fn rank(order: &[&str], value: &str) -> u64 {
    order
        .iter()
        .position(|item| *item == value)
        .unwrap_or(order.len()) as u64
}

fn slot_terminals(
    choices: &[fabric_engine::verilog_constraints::PortChoice],
    slots: &[&str],
) -> Vec<String> {
    let mut result = vec![String::new(); slots.len()];
    for choice in choices {
        let index = slots
            .iter()
            .position(|slot| {
                *slot == format!("{}/{}[{}]", choice.owner, choice.interface, choice.position)
            })
            .unwrap_or_else(|| panic!("port choice outside the declared pools: {choice:?}"));
        result[index] = choice.terminal.clone();
    }
    assert!(result.iter().all(|t| !t.is_empty()), "{choices:?}");
    result
}

fn round_trip(design: &ResolvedPoolModel) {
    let (seal, db) =
        fabric_engine::model_store::physical::open_archive(design.archive.path()).unwrap();
    assert_eq!(seal, design.seal);
    let reopened = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let reopened_res: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(
            fabric_engine::term_graph::producer_fact(&reopened, "resolution")
                .unwrap()
                .expect("resolution evidence"),
        )
        .unwrap();
    assert_eq!(
        serde_json::to_value(&reopened_res).unwrap(),
        serde_json::to_value(&design.resolution).unwrap()
    );
    assert_eq!(
        serde_json::to_value(placed_bandwidth_from_stored(&reopened)).unwrap(),
        serde_json::to_value(&design.bandwidth_constraints).unwrap()
    );
    assert_eq!(hop_pins_from_db(&db), design.hop_pins);
    assert_eq!(
        serde_json::to_value(cable_configs_from_stored(&reopened)).unwrap(),
        serde_json::to_value(&design.link_configurations).unwrap()
    );
    assert_eq!(
        serde_json::to_value(reopened.fabric().unwrap()).unwrap(),
        serde_json::to_value(&design.fabric).unwrap()
    );
}

// ---------------------------------------------------------------------------
// Aggregate bandwidth on pool pins.
// ---------------------------------------------------------------------------

/// Leaf terminals and the exact configured rates (Gb/s) each one supports.
const LEAF: [(&str, &[u64]); 4] = [
    ("t0", &[100]),
    ("t1", &[100, 200]),
    ("t2", &[200]),
    ("t3", &[400]),
];
const DOWN_POOL: [&str; 4] = ["t0", "t1", "t2", "t3"];
const UP_POOL: [&str; 3] = ["t0", "t2", "t3"];
/// Canonical slot order: interface `down` precedes `up`.
const AGG_SLOTS: [&str; 3] = [
    "boundary/sw/down[0]",
    "boundary/sw/down[1]",
    "boundary/sw/up[0]",
];
/// One cable per slot, in slot order.
const AGG_CABLES: [&str; 3] = ["boundary/cable0", "boundary/cable1", "boundary/cable2"];

fn rate_mode(rate: u64) -> String {
    format!("eth{rate}")
}

fn leaf_rates(terminal: &str) -> &'static [u64] {
    LEAF.iter().find(|(id, _)| *id == terminal).unwrap().1
}

fn aggregate_specifications(unknown_rate_t2: bool) -> Value {
    let source =
        json!({"title":"Illustrative pool aggregate fixture","reference":"fixture","revision":"1"});
    let all_modes = |unknown: bool| -> Vec<Value> {
        [100u64, 200, 400]
            .iter()
            .map(|r| {
                let rate = (!(unknown && *r == 200)).then_some(r * G);
                mode(&rate_mode(*r), rate)
            })
            .collect()
    };
    let leaf_terminals: Vec<Value> = LEAF
        .iter()
        .enumerate()
        .map(|(index, (id, rates))| {
            let modes: Vec<String> = rates.iter().map(|r| rate_mode(*r)).collect();
            json!({"id":id,"logical_index":index,"modes":modes,"connector":"LcDuplex"})
        })
        .collect();
    let all: Vec<String> = [100u64, 200, 400].iter().map(|r| rate_mode(*r)).collect();
    let fixed = |id: &str| json!({"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":[id]},"required":true});
    json!({
        "format":"computwin.specifications.v1",
        "components":[
            {"id":"example.pool-leaf.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,
             "interfaces":{
                "down":{"direction":"inout","granularity":"link",
                    "binding":{"kind":"pool","width":2,"allowed":DOWN_POOL},"required":true},
                "up":{"direction":"inout","granularity":"link",
                    "binding":{"kind":"pool","width":1,"allowed":UP_POOL},"required":true}},
             "terminals":leaf_terminals,
             "modes":all_modes(unknown_rate_t2),
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"example.host.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":fixed("nic0")},
             "terminals":[{"id":"nic0","logical_index":0,"modes":all,"connector":"LcDuplex"}],
             "modes":all_modes(unknown_rate_t2),
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"example.fiber.v1","revision":"1","kind":"cable","source":source,
             "interfaces":{"a":fixed("a"),"b":fixed("b")},
             "terminals":[{"id":"a","modes":all,"connector":"LcDuplex"},
                          {"id":"b","modes":all,"connector":"LcDuplex"}],
             "modes":all_modes(unknown_rate_t2),
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}}}
        ]
    })
}

const AGG_HDL: &str = r#"(* blackbox, rt_spec = "example.pool-leaf.v1" *)
module leaf(inout wire [1:0] down, inout wire [0:0] up); endmodule
(* blackbox, rt_spec = "example.host.v1" *)
module host(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module pod;
    wire [1:0] d_leaf, d_host;
    wire [0:0] u_leaf;
    wire u_host;
    leaf sw(.down(d_leaf), .up(u_leaf));
    host h0(.uplink(d_host[0]));
    host h1(.uplink(d_host[1]));
    host spine(.uplink(u_host));
    fiber cable0(.a(d_leaf[0]), .b(d_host[0]));
    fiber cable1(.a(d_leaf[1]), .b(d_host[1]));
    fiber cable2(.a(u_leaf[0]), .b(u_host));
endmodule
module design; pod boundary(); endmodule
"#;

/// The same pod with the two downlink hosts wrapped in an ordinary HDL
/// hierarchy cell `hp` whose declared port list is `links[1:0]`.
const AGG_HDL_CELLS: &str = r#"(* blackbox, rt_spec = "example.pool-leaf.v1" *)
module leaf(inout wire [1:0] down, inout wire [0:0] up); endmodule
(* blackbox, rt_spec = "example.host.v1" *)
module host(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module hostpair(inout wire [1:0] links);
    host h0(.uplink(links[0]));
    host h1(.uplink(links[1]));
endmodule
module pod;
    wire [1:0] d_leaf, d_host;
    wire [0:0] u_leaf;
    wire u_host;
    leaf sw(.down(d_leaf), .up(u_leaf));
    hostpair hp(.links(d_host));
    host spine(.uplink(u_host));
    fiber cable0(.a(d_leaf[0]), .b(d_host[0]));
    fiber cable1(.a(d_leaf[1]), .b(d_host[1]));
    fiber cable2(.a(u_leaf[0]), .b(u_host));
endmodule
module design; pod boundary(); endmodule
"#;

#[derive(Debug, Clone, Default)]
struct AggCase {
    ratio: (u64, u64),
    /// Inclusive configured floor (Gb/s) on the uplink net.
    uplink_floor: Option<u64>,
    pin: Option<(usize, &'static str)>,
    preference: Option<(usize, &'static [&'static str])>,
    objectives: Vec<&'static str>,
    /// Author the downlinks as the whole `down` vector pin instead of its
    /// two scalar members. Both forms denote the same member set.
    bus: bool,
    /// Author the sets as cell instances on `AGG_HDL_CELLS`: downlinks are the
    /// hierarchy cell `hp`, uplinks the black-box host `spine`. They reach the
    /// same three cables, so the oracle is unchanged.
    cells: bool,
}
impl AggCase {
    fn hdl(&self) -> &'static str {
        if self.cells {
            AGG_HDL_CELLS
        } else {
            AGG_HDL
        }
    }
    fn script(&self) -> String {
        let downlinks = if self.bus {
            "[get_pins boundary/sw/down]"
        } else {
            "[concat [get_pins {boundary/sw/down[0]}] [get_pins {boundary/sw/down[1]}]]"
        };
        let sets = if self.cells {
            "set_property RT_BANDWIDTH_DOWNLINK_CELLS [get_cells boundary/hp] [get_cells boundary]\n\
             set_property RT_BANDWIDTH_UPLINK_CELLS [get_cells boundary/spine] [get_cells boundary]\n"
                .to_owned()
        } else {
            format!(
                "set_property RT_BANDWIDTH_DOWNLINKS {downlinks} [get_cells boundary]\n\
                 set_property RT_BANDWIDTH_UPLINKS [get_pins {{boundary/sw/up[0]}}] [get_cells boundary]\n"
            )
        };
        let mut script = format!(
            "{sets}set_property RT_MAX_OVERSUBSCRIPTION {{{} {}}} [get_cells boundary]\n",
            self.ratio.0, self.ratio.1
        );
        if let Some(floor) = self.uplink_floor {
            script.push_str(&format!(
                "set_property RT_MIN_RATE_BPS {} [get_nets {{boundary/u_leaf[0]}}]\n",
                floor * G
            ));
        }
        if let Some((slot, terminal)) = self.pin {
            script.push_str(&format!(
                "set_property RT_PHYSICAL_PORT {terminal} [get_pins {{{}}}]\n",
                AGG_SLOTS[slot]
            ));
        }
        if let Some((slot, order)) = self.preference {
            script.push_str(&format!(
                "set_property RT_PREFERRED_PORT {{{}}} [get_pins {{{}}}]\n",
                order.join(" "),
                AGG_SLOTS[slot]
            ));
        }
        script
    }
}

#[derive(Debug, Clone)]
struct AggOracle {
    terminals: [&'static str; 3],
    /// Lexicographically least feasible mode-ID tuple, in cable order.
    modes: Option<[String; 3]>,
    ranks: Vec<Vec<u64>>,
}

fn aggregate_oracle(case: &AggCase) -> Vec<AggOracle> {
    let mut result = Vec::new();
    for d0 in DOWN_POOL {
        for d1 in DOWN_POOL {
            for u in UP_POOL {
                let terminals = [d0, d1, u];
                if BTreeSet::from(terminals).len() != 3 {
                    continue;
                }
                if case.pin.is_some_and(|(slot, t)| terminals[slot] != t) {
                    continue;
                }
                // Exact integer accounting over every configured rate tuple.
                let mut best: Option<[String; 3]> = None;
                for &r0 in leaf_rates(d0) {
                    for &r1 in leaf_rates(d1) {
                        for &ru in leaf_rates(u) {
                            if case.uplink_floor.is_some_and(|floor| ru < floor) {
                                continue;
                            }
                            let (n, d) = case.ratio;
                            if u128::from(r0 + r1) * u128::from(d) > u128::from(ru) * u128::from(n)
                            {
                                continue;
                            }
                            let modes = [rate_mode(r0), rate_mode(r1), rate_mode(ru)];
                            if best.as_ref().is_none_or(|b| modes < *b) {
                                best = Some(modes);
                            }
                        }
                    }
                }
                let ranks = if best.is_some() {
                    case.objectives
                        .iter()
                        .map(|objective| match *objective {
                            "RT_PREFERRED_PORT" => case
                                .preference
                                .map(|(slot, order)| vec![rank(order, terminals[slot])])
                                .unwrap_or_default(),
                            other => panic!("oracle lacks objective {other}"),
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                result.push(AggOracle {
                    terminals,
                    modes: best,
                    ranks,
                });
            }
        }
    }
    assert!(result.windows(2).all(|w| w[0].terminals < w[1].terminals));
    result
}

fn agg_selection<'a>(case: &AggCase, candidates: &'a [AggOracle]) -> Option<&'a AggOracle> {
    let feasible = candidates.iter().filter(|c| c.modes.is_some());
    if case.objectives.is_empty() {
        return feasible.into_iter().next();
    }
    feasible.min_by(|a, b| (&a.ranks, a.terminals).cmp(&(&b.ranks, b.terminals)))
}

fn agg_check(case: &AggCase) {
    let expected = aggregate_oracle(case);
    let selection = agg_selection(case, &expected);
    let dir = write_project(
        case.hdl(),
        &aggregate_specifications(false),
        &case.script(),
        &case.objectives,
    );
    let outcome = resolve(dir.path());
    match (selection, outcome) {
        (Some(chosen), Ok(design)) => {
            let selected = slot_terminals(&design.resolution.selected_ports, &AGG_SLOTS);
            assert_eq!(selected, chosen.terminals.map(String::from), "{case:?}");
            // Realized wiring uses the selected pool terminals.
            for (slot, cable) in AGG_CABLES.iter().enumerate() {
                let connection = design
                    .fabric
                    .connections
                    .iter()
                    .find(|c| c.cable_name.as_deref() == Some(cable))
                    .unwrap_or_else(|| panic!("missing {cable}"));
                let leaf_end = format!("boundary/sw/{}", selected[slot]);
                assert!(
                    connection.src_path == leaf_end || connection.dst_path == leaf_end,
                    "{case:?}: {connection:?}"
                );
                // Exact selected configured modes and rates.
                let configured = &design.link_configurations[*cable];
                let mode = &chosen.modes.as_ref().unwrap()[slot];
                assert_eq!(&configured.mode, mode, "{case:?}");
                assert_eq!(
                    configured.rate_bps,
                    Some(mode[3..].parse::<u64>().unwrap() * G),
                    "{case:?}"
                );
            }
            // Captured aggregate evidence names the selected pool terminals.
            if !case.cells {
                for (slot, pin) in AGG_SLOTS.iter().enumerate() {
                    assert_eq!(
                        design.bandwidth_constraints.pins[*pin].terminal, selected[slot],
                        "{case:?}"
                    );
                }
            }
            let evaluated = &design.resolution.candidates;
            if case.objectives.is_empty() {
                let first = expected.iter().position(|c| c.modes.is_some()).unwrap();
                assert_eq!(evaluated.len(), first + 1, "{case:?}");
            } else {
                assert_eq!(evaluated.len(), expected.len(), "{case:?}");
            }
            for (engine, oracle) in evaluated.iter().zip(&expected) {
                assert_eq!(
                    slot_terminals(&engine.ports, &AGG_SLOTS),
                    oracle.terminals.map(String::from),
                    "{case:?}"
                );
                assert_eq!(
                    engine.feasible,
                    oracle.modes.is_some(),
                    "{case:?} {oracle:?}"
                );
                if engine.feasible {
                    assert_eq!(engine.objective_ranks.as_ref(), Some(&oracle.ranks));
                } else {
                    assert!(engine.constraint_failure.is_some(), "{case:?}");
                }
            }
            round_trip(&design);
        }
        (None, Err(error)) => match error.downcast_ref::<ResolutionFailure>() {
            Some(ResolutionFailure::Infeasible(candidates)) => {
                assert_eq!(candidates.len(), expected.len(), "{case:?}: {error:#}");
                for (engine, oracle) in candidates.iter().zip(&expected) {
                    assert_eq!(
                        slot_terminals(&engine.ports, &AGG_SLOTS),
                        oracle.terminals.map(String::from)
                    );
                    assert!(!engine.feasible && engine.constraint_failure.is_some());
                }
            }
            _ => panic!("{case:?}: expected exhaustive infeasibility, got {error:#}"),
        },
        (Some(chosen), Err(error)) => {
            panic!("{case:?}: oracle feasible {chosen:?}, engine failed: {error:#}")
        }
        (None, Ok(design)) => panic!(
            "{case:?}: oracle infeasible, engine selected {:?}",
            design.resolution.selected_ports
        ),
    }
}

fn exhaustive_aggregate_cases(bus: bool, cells: bool) {
    const RATIOS: [(u64, u64); 3] = [(1, 1), (2, 1), (3, 1)];
    const FLOORS: [Option<u64>; 3] = [None, Some(200), Some(400)];
    const PINS: [Option<(usize, &str)>; 3] = [None, Some((2, "t0")), Some((0, "t3"))];
    const UP_ORDER: &[&str] = &["t3", "t2", "t0"];
    const DOWN_ORDER: &[&str] = &["t0", "t1"];
    let preferences: [(Option<(usize, &'static [&'static str])>, Vec<&str>); 4] = [
        (None, vec![]),
        (None, vec!["RT_PREFERRED_PORT"]),
        (Some((2, UP_ORDER)), vec!["RT_PREFERRED_PORT"]),
        (Some((1, DOWN_ORDER)), vec!["RT_PREFERRED_PORT"]),
    ];
    let mut cases = 0;
    let mut infeasible = 0;
    for ratio in RATIOS {
        for uplink_floor in FLOORS {
            for pin in PINS {
                for (preference, objectives) in &preferences {
                    let case = AggCase {
                        ratio,
                        uplink_floor,
                        pin,
                        preference: *preference,
                        objectives: objectives.clone(),
                        bus,
                        cells,
                    };
                    if agg_selection(&case, &aggregate_oracle(&case)).is_none() {
                        infeasible += 1;
                    }
                    agg_check(&case);
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 108);
    // The space contains both feasible and exhaustively infeasible cases.
    assert!(infeasible > 0 && infeasible < cases, "{infeasible}");
}

#[test]
fn exhaustive_aggregate_pool_oracle_matches_selection_rates_and_infeasibility() {
    exhaustive_aggregate_cases(false, false);
}

/// RT-ARCH-124: cell-instance membership. The same independent 108-case oracle
/// must match when downlinks are a hierarchy cell's declared port list and the
/// uplink is a black-box device's declared ports.
#[test]
fn exhaustive_aggregate_oracle_holds_for_cell_instance_members() {
    exhaustive_aggregate_cases(false, true);
}

/// RT-ARCH-124: a whole-vector pin is an authored aggregate member set beyond
/// enumerated scalar pins. The same independent oracle (which knows only the
/// two downlink slots, never pin spellings) must match all 108 cases.
#[test]
fn exhaustive_aggregate_oracle_holds_for_whole_vector_downlinks() {
    exhaustive_aggregate_cases(true, false);
}

fn bus_error(script: &str) -> anyhow::Error {
    let dir = write_project(AGG_HDL, &aggregate_specifications(false), script, &[]);
    resolve(dir.path()).unwrap_err()
}

#[test]
fn whole_vector_aggregate_aliases_and_overlaps_are_input_errors() {
    let bound = "set_property RT_MAX_OVERSUBSCRIPTION {3 1} [get_cells boundary]\n";
    let up =
        "set_property RT_BANDWIDTH_UPLINKS [get_pins {boundary/sw/up[0]}] [get_cells boundary]\n";
    let cases = [
        // The vector and one of its own members in the same set.
        (
            format!("set_property RT_BANDWIDTH_DOWNLINKS [concat [get_pins boundary/sw/down] [get_pins {{boundary/sw/down[1]}}]] [get_cells boundary]\n{up}{bound}"),
            "duplicate aggregate pin",
        ),
        // A vector downlink whose member is also an uplink.
        (
            format!("set_property RT_BANDWIDTH_DOWNLINKS [get_pins boundary/sw/down] [get_cells boundary]\nset_property RT_BANDWIDTH_UPLINKS [get_pins {{boundary/sw/down[0]}}] [get_cells boundary]\n{bound}"),
            "overlap",
        ),
        // A vector outside the typed boundary cell.
        (
            format!("set_property RT_BANDWIDTH_DOWNLINKS [get_pins boundary/sw/down] [get_cells boundary/h0]\nset_property RT_BANDWIDTH_UPLINKS [get_pins {{boundary/sw/up[0]}}] [get_cells boundary/h0]\nset_property RT_MAX_OVERSUBSCRIPTION {{3 1}} [get_cells boundary/h0]\n"),
            "outside typed boundary",
        ),
    ];
    for (script, expected) in cases {
        let error = bus_error(&script);
        assert!(
            error.downcast_ref::<ResolutionFailure>().is_none(),
            "{expected}: {error:#}"
        );
        assert!(
            format!("{error:#}").contains(expected),
            "{expected}: {error:#}"
        );
    }
}

#[test]
fn fixed_whole_vector_downlinks_equal_their_scalar_members() {
    // Same fixture with both interfaces bound to fixed terminals.
    let mut specifications = aggregate_specifications(false);
    specifications["components"][0]["interfaces"]["down"]["binding"] =
        json!({"kind":"fixed","terminals":["t1","t2"]});
    specifications["components"][0]["interfaces"]["up"]["binding"] =
        json!({"kind":"fixed","terminals":["t3"]});
    let compile = |bus: bool, ratio: (u64, u64)| {
        let case = AggCase {
            ratio,
            bus,
            ..Default::default()
        };
        let dir = write_project(AGG_HDL, &specifications, &case.script(), &[]);
        resolve(dir.path())
    };
    for ratio in [(1, 1), (2, 1), (3, 1)] {
        match (compile(false, ratio), compile(true, ratio)) {
            (Ok(scalar), Ok(vector)) => {
                assert_eq!(
                    serde_json::to_value(&vector.link_configurations).unwrap(),
                    serde_json::to_value(&scalar.link_configurations).unwrap(),
                    "{ratio:?}"
                );
                assert_eq!(
                    serde_json::to_value(&vector.bandwidth_constraints).unwrap(),
                    serde_json::to_value(&scalar.bandwidth_constraints).unwrap(),
                    "{ratio:?}"
                );
                round_trip(&vector);
            }
            (Err(scalar), Err(vector)) => {
                let kind = |e: &anyhow::Error| {
                    matches!(
                        e.downcast_ref::<ResolutionFailure>(),
                        Some(ResolutionFailure::Infeasible(_))
                    )
                };
                assert!(
                    kind(&scalar) && kind(&vector),
                    "{ratio:?}: {scalar:#} / {vector:#}"
                );
            }
            (scalar, vector) => panic!(
                "{ratio:?}: forms disagree: scalar ok={} vector ok={}",
                scalar.is_ok(),
                vector.is_ok()
            ),
        }
    }
    // At 1:1 the fixed 400G uplink carries both downlinks (at most 400G).
    assert!(compile(true, (1, 1)).is_ok());
}

#[test]
fn persisted_whole_vector_members_must_be_complete_and_exact() {
    let case = AggCase {
        ratio: (3, 1),
        bus: true,
        ..Default::default()
    };
    let dir = write_project(
        AGG_HDL,
        &aggregate_specifications(false),
        &case.script(),
        &[],
    );
    let design = resolve(dir.path()).unwrap();
    // The vector is captured as its scalar members, never as a vector key.
    let keys: Vec<_> = design.bandwidth_constraints.pins.keys().cloned().collect();
    assert_eq!(keys, AGG_SLOTS.map(String::from));
    round_trip(&design);
}

#[test]
fn aggregate_pool_preference_never_weakens_the_bound() {
    // Prefer the 100G uplink, which cannot carry any two-downlink sum at 1:1.
    let case = AggCase {
        ratio: (1, 1),
        preference: Some((2, &["t0", "t2", "t3"])),
        objectives: vec!["RT_PREFERRED_PORT"],
        ..Default::default()
    };
    let dir = write_project(
        AGG_HDL,
        &aggregate_specifications(false),
        &case.script(),
        &case.objectives,
    );
    let design = resolve(dir.path()).unwrap();
    let selected = slot_terminals(&design.resolution.selected_ports, &AGG_SLOTS);
    assert_eq!(selected[2], "t2", "{selected:?}");
    // Changing only the preference changes the decision; hard bound still holds.
    let case = AggCase {
        preference: Some((2, &["t3", "t2", "t0"])),
        ..case
    };
    let dir = write_project(
        AGG_HDL,
        &aggregate_specifications(false),
        &case.script(),
        &case.objectives,
    );
    let design = resolve(dir.path()).unwrap();
    let selected = slot_terminals(&design.resolution.selected_ports, &AGG_SLOTS);
    assert_eq!(selected[2], "t3", "{selected:?}");
    agg_check(&case);
}

#[test]
fn unknown_rate_on_a_pool_alternative_is_missing_fact_not_infeasibility() {
    // t1/t2 offer eth200 whose rate is unknown. With a ranked objective every
    // candidate is evaluated, so an unknown alternative is reached and must be
    // reported as incomplete facts, never as an exhaustive infeasibility proof.
    let case = AggCase {
        ratio: (1, 1),
        objectives: vec!["RT_PREFERRED_PORT"],
        ..Default::default()
    };
    let dir = write_project(
        AGG_HDL,
        &aggregate_specifications(true),
        &case.script(),
        &case.objectives,
    );
    let error = resolve(dir.path()).unwrap_err();
    assert!(
        error.downcast_ref::<ResolutionFailure>().is_none(),
        "{error:#}"
    );
    assert!(
        format!("{error:#}").contains("known positive configured link rates"),
        "{error:#}"
    );
}

#[test]
fn persisted_aggregate_pool_evidence_must_match_the_selected_ports() {
    let case = AggCase {
        ratio: (3, 1),
        preference: Some((1, &["t0", "t1"])),
        objectives: vec!["RT_PREFERRED_PORT"],
        ..Default::default()
    };
    let dir = write_project(
        AGG_HDL,
        &aggregate_specifications(false),
        &case.script(),
        &case.objectives,
    );
    let design = resolve(dir.path()).unwrap();
    round_trip(&design);
    let pins = &design.bandwidth_constraints.pins;
    let d0 = &pins["boundary/sw/down[0]"].terminal;
    let d1 = &pins["boundary/sw/down[1]"].terminal;
    assert_ne!(d0, d1);
    let selected = slot_terminals(&design.resolution.selected_ports, &AGG_SLOTS);
    assert_eq!(d0, &selected[0]);
    assert_eq!(d1, &selected[1]);
}

// ---------------------------------------------------------------------------
// Hop/domain obligations on pool pins.
// ---------------------------------------------------------------------------

// Explicit domains must cover every lowered NIC terminal. Every pool member is
// attached here (width 3 of 3), so each candidate is a permutation; spare pool
// members are covered separately below.
const HOP_TERMINALS: [&str; 3] = ["p0", "p1", "p2"];
const HOP_SLOTS: [&str; 6] = [
    "left/uplink[0]",
    "left/uplink[1]",
    "left/uplink[2]",
    "right/uplink[0]",
    "right/uplink[1]",
    "right/uplink[2]",
];
const HOP_MODES: [&str; 2] = ["eth100", "eth200"];

fn hop_modes(terminal: &str) -> &'static [&'static str] {
    match terminal {
        "p0" => &["eth100"],
        "p1" => &["eth100", "eth200"],
        "p2" => &["eth200"],
        _ => unreachable!(),
    }
}

const HOP_HDL: &str = r#"(* blackbox, rt_spec = "example.pool-server.v1" *)
module server(inout wire [2:0] uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module design;
    wire [2:0] left_end, right_end;
    server left(.uplink(left_end));
    server right(.uplink(right_end));
    fiber cable0(.a(left_end[0]), .b(right_end[0]));
    fiber cable1(.a(left_end[1]), .b(right_end[1]));
    fiber cable2(.a(left_end[2]), .b(right_end[2]));
endmodule
"#;

fn hop_specifications(allowed: &[&str]) -> Value {
    let terminals: Vec<Value> = allowed
        .iter()
        .enumerate()
        .map(|(index, id)| {
            let modes = if HOP_TERMINALS.contains(id) {
                hop_modes(id)
            } else {
                &HOP_MODES
            };
            json!({"id":id,"logical_index":index,"modes":modes,"connector":"LcDuplex"})
        })
        .collect();
    let fiber_terminal = |id: &str| json!({"id":id,"modes":HOP_MODES,"connector":"LcDuplex"});
    let fixed = |id: &str| json!({"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":[id]},"required":true});
    let source =
        json!({"title":"Illustrative pool hop fixture","reference":"fixture","revision":"1"});
    let modes = vec![mode("eth100", Some(100 * G)), mode("eth200", Some(200 * G))];
    json!({
        "format":"computwin.specifications.v1",
        "components":[
            {"id":"example.pool-server.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":{"direction":"inout","granularity":"link",
                "binding":{"kind":"pool","width":3,"allowed":allowed},"required":true}},
             "terminals":terminals,"modes":modes,
             "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"example.fiber.v1","revision":"1","kind":"cable","source":source,
             "interfaces":{"a":fixed("a"),"b":fixed("b")},
             "terminals":[fiber_terminal("a"),fiber_terminal("b")],"modes":modes,
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}}}
        ]
    })
}

#[derive(Debug, Clone, Default)]
struct HopCase {
    required: [Option<&'static str>; 2],
    pinned_right2: Option<&'static str>,
    /// Paired domains follow the cables; crossed domains pair unconnected NICs.
    crossed: bool,
    preferred_left0: Option<&'static [&'static str]>,
    objectives: Vec<&'static str>,
}
impl HopCase {
    /// Domain membership by slot index.
    fn planes(&self) -> [[usize; 2]; 3] {
        if self.crossed {
            [[0, 4], [1, 5], [2, 3]]
        } else {
            [[0, 3], [1, 4], [2, 5]]
        }
    }
    fn script(&self) -> String {
        let mut script = String::new();
        for (plane, members) in self.planes().iter().enumerate() {
            script.push_str(&format!(
                "create_network_domain plane{plane}\n\
                 set_property RT_REACHABILITY_TERMINALS [concat [get_pins {{{}}}] [get_pins {{{}}}]] [get_domains plane{plane}]\n\
                 set_property RT_MAX_HOP_COUNT 1 [get_domains plane{plane}]\n",
                HOP_SLOTS[members[0]], HOP_SLOTS[members[1]]
            ));
        }
        for (index, required) in self.required.iter().enumerate() {
            if let Some(mode) = required {
                script.push_str(&format!(
                    "set_property RT_REQUIRE_MODE {mode} [get_nets {{left_end[{index}]}}]\n"
                ));
            }
        }
        if let Some(terminal) = self.pinned_right2 {
            script.push_str(&format!(
                "set_property RT_PHYSICAL_PORT {terminal} [get_pins {{right/uplink[2]}}]\n"
            ));
        }
        if let Some(order) = self.preferred_left0 {
            script.push_str(&format!(
                "set_property RT_PREFERRED_PORT {{{}}} [get_pins {{left/uplink[0]}}]\n",
                order.join(" ")
            ));
        }
        script
    }
}

#[derive(Debug, Clone)]
struct HopOracle {
    terminals: [&'static str; 6],
    feasible: bool,
    ranks: Vec<Vec<u64>>,
}

fn permutations() -> Vec<[&'static str; 3]> {
    let mut result = Vec::new();
    for a in HOP_TERMINALS {
        for b in HOP_TERMINALS {
            for c in HOP_TERMINALS {
                if a != b && b != c && a != c {
                    result.push([a, b, c]);
                }
            }
        }
    }
    result
}

fn hop_oracle(case: &HopCase) -> Vec<HopOracle> {
    let mut result = Vec::new();
    for left in permutations() {
        for right in permutations() {
            if case.pinned_right2.is_some_and(|pin| pin != right[2]) {
                continue;
            }
            let terminals = [left[0], left[1], left[2], right[0], right[1], right[2]];
            let mut feasible = true;
            for cable in 0..3 {
                let required = case.required.get(cable).copied().flatten();
                feasible &= HOP_MODES.iter().any(|m| {
                    hop_modes(left[cable]).contains(m)
                        && hop_modes(right[cable]).contains(m)
                        && required.is_none_or(|r| r == *m)
                });
            }
            // cable k joins slots k and 3+k in one GraphIR edge; servers do
            // not forward. A pair is within the one-hop cap exactly when one
            // cable joins it; otherwise it is unreachable.
            for [a, b] in case.planes() {
                feasible &= b == a + 3;
            }
            let ranks = if feasible {
                case.objectives
                    .iter()
                    .map(|objective| match *objective {
                        "RT_PREFERRED_PORT" => case
                            .preferred_left0
                            .map(|order| vec![rank(order, left[0])])
                            .unwrap_or_default(),
                        other => panic!("oracle lacks objective {other}"),
                    })
                    .collect()
            } else {
                Vec::new()
            };
            result.push(HopOracle {
                terminals,
                feasible,
                ranks,
            });
        }
    }
    assert!(result.windows(2).all(|w| w[0].terminals < w[1].terminals));
    result
}

fn hop_check(case: &HopCase) {
    let expected = hop_oracle(case);
    let feasible = expected.iter().filter(|c| c.feasible);
    let selection = if case.objectives.is_empty() {
        feasible.into_iter().next()
    } else {
        feasible.min_by(|a, b| (&a.ranks, a.terminals).cmp(&(&b.ranks, b.terminals)))
    };
    let dir = write_project(
        HOP_HDL,
        &hop_specifications(&HOP_TERMINALS),
        &case.script(),
        &case.objectives,
    );
    let outcome = resolve(dir.path());
    match (selection, outcome) {
        (Some(chosen), Ok(design)) => {
            let selected = slot_terminals(&design.resolution.selected_ports, &HOP_SLOTS);
            assert_eq!(selected, chosen.terminals.map(String::from), "{case:?}");
            // Domain membership is exactly the selected physical terminals.
            for (plane, members) in case.planes().iter().enumerate() {
                let mut expected_members: Vec<String> = members
                    .iter()
                    .map(|slot| {
                        let owner = HOP_SLOTS[*slot].split('/').next().unwrap();
                        format!("{owner}/{}", selected[*slot])
                    })
                    .collect();
                expected_members.sort();
                assert_eq!(
                    design.fabric.required_reachability_domains[&format!("domain:plane{plane}")],
                    expected_members,
                    "{case:?}"
                );
            }
            for (slot, pin) in HOP_SLOTS.iter().enumerate() {
                assert_eq!(design.hop_pins[*pin], selected[slot], "{case:?}");
            }
            let evaluated = &design.resolution.candidates;
            if case.objectives.is_empty() {
                let first = expected.iter().position(|c| c.feasible).unwrap();
                assert_eq!(evaluated.len(), first + 1, "{case:?}");
            } else {
                assert_eq!(evaluated.len(), expected.len(), "{case:?}");
            }
            for (engine, oracle) in evaluated.iter().zip(&expected) {
                assert_eq!(
                    slot_terminals(&engine.ports, &HOP_SLOTS),
                    oracle.terminals.map(String::from)
                );
                assert_eq!(engine.feasible, oracle.feasible, "{case:?} {oracle:?}");
                if oracle.feasible {
                    assert_eq!(engine.objective_ranks.as_ref(), Some(&oracle.ranks));
                } else {
                    assert!(engine.constraint_failure.is_some(), "{case:?}");
                }
            }
            round_trip(&design);
        }
        (None, Err(error)) => match error.downcast_ref::<ResolutionFailure>() {
            Some(ResolutionFailure::Infeasible(candidates)) => {
                assert_eq!(candidates.len(), expected.len(), "{case:?}: {error:#}");
                for (engine, oracle) in candidates.iter().zip(&expected) {
                    assert_eq!(
                        slot_terminals(&engine.ports, &HOP_SLOTS),
                        oracle.terminals.map(String::from)
                    );
                    assert!(!engine.feasible && engine.constraint_failure.is_some());
                }
            }
            _ => panic!("{case:?}: expected exhaustive infeasibility, got {error:#}"),
        },
        (Some(chosen), Err(error)) => {
            panic!("{case:?}: oracle feasible {chosen:?}, engine failed: {error:#}")
        }
        (None, Ok(design)) => panic!(
            "{case:?}: oracle infeasible, engine selected {:?}",
            design.resolution.selected_ports
        ),
    }
}

#[test]
fn exhaustive_hop_domain_pool_oracle_matches_membership_and_infeasibility() {
    const REQUIRED: [Option<&str>; 3] = [None, Some("eth100"), Some("eth200")];
    const PINS: [Option<&str>; 3] = [None, Some("p0"), Some("p2")];
    const ORDER: &[&str] = &["p2", "p1", "p0"];
    let mut cases = 0;
    let mut infeasible = 0;
    for required0 in REQUIRED {
        for required1 in REQUIRED {
            for pin in PINS {
                for crossed in [false, true] {
                    for (preferred, objectives) in
                        [(None, vec![]), (Some(ORDER), vec!["RT_PREFERRED_PORT"])]
                    {
                        let case = HopCase {
                            required: [required0, required1],
                            pinned_right2: pin,
                            crossed,
                            preferred_left0: preferred,
                            objectives,
                        };
                        if !hop_oracle(&case).iter().any(|c| c.feasible) {
                            infeasible += 1;
                        }
                        hop_check(&case);
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 108);
    assert!(infeasible > 0 && infeasible < cases, "{infeasible}");
}

#[test]
fn hop_pool_whole_vector_pin_remains_an_input_error() {
    let script = "create_network_domain plane0\n\
        set_property RT_REACHABILITY_TERMINALS [concat [get_pins {left/uplink}] [get_pins {right/uplink}]] [get_domains plane0]\n";
    let dir = write_project(HOP_HDL, &hop_specifications(&HOP_TERMINALS), script, &[]);
    let error = resolve(dir.path()).unwrap_err();
    assert!(
        error.downcast_ref::<ResolutionFailure>().is_none(),
        "{error:#}"
    );
}

#[test]
fn unattached_spare_pool_member_is_a_domain_coverage_input_error_not_infeasibility() {
    // A fourth permitted terminal is lowered as a physical NIC but no pin can
    // name it, so explicit domains cannot cover it. This is the documented
    // boundary of the domain coverage contract, never an infeasibility claim.
    let dir = write_project(
        HOP_HDL,
        &hop_specifications(&["p0", "p1", "p2", "p3"]),
        &HopCase::default().script(),
        &[],
    );
    let error = resolve(dir.path()).unwrap_err();
    assert!(
        error.downcast_ref::<ResolutionFailure>().is_none(),
        "{error:#}"
    );
    assert!(
        format!("{error:#}").contains("omit NIC terminals"),
        "{error:#}"
    );
}

#[test]
fn persisted_hop_pool_evidence_must_match_the_selected_ports() {
    let case = HopCase::default();
    let dir = write_project(
        HOP_HDL,
        &hop_specifications(&HOP_TERMINALS),
        &case.script(),
        &[],
    );
    let design = resolve(dir.path()).unwrap();
    round_trip(&design);
    let selected = slot_terminals(&design.resolution.selected_ports, &HOP_SLOTS);
    for (slot, pin) in HOP_SLOTS.iter().enumerate() {
        assert_eq!(design.hop_pins[*pin], selected[slot]);
    }
}

const CELL_SETS: &str =
    "set_property RT_BANDWIDTH_DOWNLINK_CELLS [get_cells boundary/hp] [get_cells boundary]\n\
     set_property RT_BANDWIDTH_UPLINK_CELLS [get_cells boundary/spine] [get_cells boundary]\n";
const PIN_SETS: &str = "set_property RT_BANDWIDTH_DOWNLINKS [concat [get_pins {boundary/hp/h0/uplink}] [get_pins {boundary/hp/h1/uplink}]] [get_cells boundary]\n\
     set_property RT_BANDWIDTH_UPLINKS [get_pins {boundary/spine/uplink}] [get_cells boundary]\n";

fn cell_project(sets: &str, ratio: (u64, u64), hdl: &str) -> tempfile::TempDir {
    let script = format!(
        "{sets}set_property RT_MAX_OVERSUBSCRIPTION {{{} {}}} [get_cells boundary]\n",
        ratio.0, ratio.1
    );
    write_project(hdl, &aggregate_specifications(false), &script, &[])
}

/// Cell-instance membership equals the explicit pins it denotes: the same
/// selected configurations and the same outcome kind at every ratio.
#[test]
fn cell_instance_members_equal_their_explicit_pins() {
    for ratio in [(1, 1), (2, 1), (3, 1)] {
        let cells = resolve(cell_project(CELL_SETS, ratio, AGG_HDL_CELLS).path());
        let pins = resolve(cell_project(PIN_SETS, ratio, AGG_HDL_CELLS).path());
        match (cells, pins) {
            (Ok(cells), Ok(pins)) => {
                assert_eq!(
                    serde_json::to_value(&cells.link_configurations).unwrap(),
                    serde_json::to_value(&pins.link_configurations).unwrap(),
                    "{ratio:?}"
                );
                assert_eq!(
                    slot_terminals(&cells.resolution.selected_ports, &AGG_SLOTS),
                    slot_terminals(&pins.resolution.selected_ports, &AGG_SLOTS),
                    "{ratio:?}"
                );
                // The hierarchy cell's declared `links[1:0]` reach h0 and h1.
                let hp = &cells.bandwidth_constraints.cells["boundary/hp"];
                assert!(hp.hierarchy);
                assert_eq!(hp.ports, [("links".to_owned(), 2)].into_iter().collect());
                assert_eq!(
                    hp.pins,
                    ["boundary/hp/h0/uplink[0]", "boundary/hp/h1/uplink[0]"].map(String::from)
                );
                // Source location of `hostpair hp(...)`: line 16 of design.v.
                let (document, range) = hp.source.rsplit_once(':').unwrap();
                assert!(document.ends_with("design.v"), "{}", hp.source);
                assert!(range.starts_with("16."), "{}", hp.source);
                let spine = &cells.bandwidth_constraints.cells["boundary/spine"];
                assert!(!spine.hierarchy);
                assert_eq!(spine.pins, ["boundary/spine/uplink".to_owned()]);
                assert_eq!(
                    cells.bandwidth_constraints.encoding.as_deref(),
                    Some(fabric_engine::verilog_bandwidth::MEMBERSHIP_ENCODING)
                );
                // Pin-only evidence keeps its original form.
                assert!(pins.bandwidth_constraints.encoding.is_none());
                assert!(pins.bandwidth_constraints.cells.is_empty());
                round_trip(&cells);
            }
            (Err(cells), Err(pins)) => {
                let infeasible = |e: &anyhow::Error| {
                    matches!(
                        e.downcast_ref::<ResolutionFailure>(),
                        Some(ResolutionFailure::Infeasible(_))
                    )
                };
                assert!(
                    infeasible(&cells) && infeasible(&pins),
                    "{ratio:?}: {cells:#} / {pins:#}"
                );
            }
            (cells, pins) => panic!(
                "{ratio:?}: forms disagree: cells ok={} pins ok={}",
                cells.is_ok(),
                pins.is_ok()
            ),
        }
    }
}

/// Membership comes only from declared netlist ports. A hierarchy cell with
/// no port list, a black box with no declared ports, a declared port bit that
/// reaches no device inside the cell, and a cable cell are input errors.
#[test]
fn cell_members_without_declared_device_ports_are_input_errors() {
    let with = |extra_modules: &str, extra_cells: &str| {
        AGG_HDL_CELLS
            .replace("module pod;", &format!("{extra_modules}\nmodule pod;"))
            .replace(
                "endmodule\nmodule design;",
                &format!("{extra_cells}\nendmodule\nmodule design;"),
            )
    };
    let mut specifications = aggregate_specifications(false);
    specifications["components"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id":"example.portless.v1","revision":"1","kind":"computer",
            "source":{"title":"Illustrative portless fixture","reference":"fixture","revision":"1"},
            "interfaces":{},"terminals":[],"modes":[],
            "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}
        }));
    let cases = [
        (
            with("module nothing; endmodule", "    nothing empty();"),
            "boundary/empty",
            "declares no ports",
        ),
        (
            with(
                "(* blackbox, rt_spec = \"example.portless.v1\" *)\nmodule portless(); endmodule",
                "    portless bare();",
            ),
            "boundary/bare",
            "declares no ports",
        ),
        (
            with(
                "module stub(inout wire a); endmodule",
                "    wire loose; stub dangling(.a(loose));",
            ),
            "boundary/dangling",
            "reaches 0 Computer/Switch pins",
        ),
        (
            // One declared bit fans out to two device pins: ambiguous, never
            // a choice of either. Lowering already rejects any net joining two
            // devices (`verilog.rs`, bare device-interface net), before aggregate
            // capture, so the membership "exactly one pin" check is defence in
            // depth for this shape.
            with(
                "module twohosts(inout wire link);\n    host a(.uplink(link));\n    host b(.uplink(link));\nendmodule",
                "    wire shared; twohosts fanned(.link(shared));",
            ),
            "boundary/fanned",
            "bare device-interface net requires an explicit physical realization policy",
        ),
        (
            AGG_HDL_CELLS.to_owned(),
            "boundary/cable0",
            "Computer/Switch device or an HDL hierarchy",
        ),
    ];
    for (hdl, member, expected) in cases {
        let script = format!(
            "set_property RT_BANDWIDTH_DOWNLINK_CELLS [get_cells {{{member}}}] [get_cells boundary]\n\
             set_property RT_BANDWIDTH_UPLINK_CELLS [get_cells boundary/spine] [get_cells boundary]\n\
             set_property RT_MAX_OVERSUBSCRIPTION {{3 1}} [get_cells boundary]\n"
        );
        let dir = write_project(&hdl, &specifications, &script, &[]);
        let error = resolve(dir.path()).unwrap_err();
        assert!(
            error.downcast_ref::<ResolutionFailure>().is_none(),
            "{member}: {error:#}"
        );
        assert!(
            format!("{error:#}").contains(expected),
            "{member}: {error:#}"
        );
    }
    // Cell and pin spellings of one side must agree; a cell outside the
    // boundary is rejected like an outside pin.
    for (script, expected) in [
        (
            format!("{CELL_SETS}set_property RT_BANDWIDTH_DOWNLINKS [get_pins {{boundary/hp/h0/uplink}}] [get_cells boundary]\nset_property RT_MAX_OVERSUBSCRIPTION {{3 1}} [get_cells boundary]\n"),
            "conflicting aggregate membership",
        ),
        (
            "set_property RT_BANDWIDTH_DOWNLINK_CELLS [get_cells boundary/hp] [get_cells boundary/spine]\n\
             set_property RT_BANDWIDTH_UPLINK_CELLS [get_cells boundary/spine] [get_cells boundary/spine]\n\
             set_property RT_MAX_OVERSUBSCRIPTION {3 1} [get_cells boundary/spine]\n"
                .to_owned(),
            "outside typed boundary",
        ),
    ] {
        let dir = write_project(AGG_HDL_CELLS, &aggregate_specifications(false), &script, &[]);
        let error = resolve(dir.path()).unwrap_err();
        assert!(
            error.downcast_ref::<ResolutionFailure>().is_none(),
            "{expected}: {error:#}"
        );
        assert!(format!("{error:#}").contains(expected), "{expected}: {error:#}");
    }
}

#[test]
fn persisted_cell_membership_rejects_tampering() {
    let dir = cell_project(CELL_SETS, (3, 1), AGG_HDL_CELLS);
    let design = resolve(dir.path()).unwrap();
    round_trip(&design);
    assert_eq!(
        design.bandwidth_constraints.encoding.as_deref(),
        Some(fabric_engine::verilog_bandwidth::MEMBERSHIP_ENCODING)
    );
    let archive = tempfile::tempdir().unwrap();
    let built = fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let sqlite = archive.path().join("model.sqlite");
    let conn = rusqlite::Connection::open(&sqlite).unwrap();
    let updated = conn
        .execute(
            "UPDATE definition_assessment SET result='{}' WHERE name='bandwidth_constraints'",
            [],
        )
        .unwrap();
    assert!(updated > 0);
    drop(conn);
    assert!(
        fabric_engine::model_store::physical::open_sealed(&sqlite, &built.seal).is_err(),
        "tampered definition_assessment must fail seal check"
    );
}
