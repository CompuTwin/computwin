#![cfg(feature = "verilog")]
//! Fiber type, grade and polarity of a fiber link (RT-ARCH-817), verified by analysis on
//! `examples/designs/lane-shuffle-two-stage`: every verdict equals a closed form of the design's
//! dimensions, and each fact, finding and state is exercised on a temporary copy of the design.
//! No saved expansion is read.
//!
//! The closed form for a leaf to spine lane. Leaf `l` of the quad is front face `l` of every
//! shuffle part; its uplink port `u` lane `y` transmits on Mpo12 position `y` and receives on
//! position `8 + y`. Lane `y` of front face `l` leaves on back face `j = (l + y) mod 4` at lane
//! position `l`, so the trunk `j` carries lane `l` and the cassette's lane `l` is the lane of leaf
//! `l`. The shuffle part crosses its fiber, so the transmit position arrives on the receive
//! position of the back lane, `8 + l`; the cassette passes it straight to the LcDuplex receive
//! position `1`, which is the spine's receive position. The cables are straight (type A) and every
//! adapter keeps its positions. Read the other way, the leaf's receive position `8 + y` becomes
//! the transmit position `l` of the back lane and then the LcDuplex transmit position `0`.
use fabric_model::optical::{
    ConstraintMode, FiberGrade, FiberState, FiberType, LinkState, OpticalBudgets, OpticalClass,
    PolarityDirection, PolarityFaultKind, PolarityState,
};
use fabric_model::polarity::{self, FaceAdapter, FiberMap, Hop};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

const LEAVES: usize = 4;
const UPLINKS: usize = 2;
const SPINES: usize = 2 * UPLINKS;
const C: usize = 1;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn example() -> PathBuf {
    root().join("examples/designs/lane-shuffle-two-stage")
}

const SPEC: &str = "specifications/configured/lane-shuffle-two-stage.json";

fn spec_value() -> Value {
    serde_json::from_str(&fs::read_to_string(root().join(SPEC)).unwrap()).unwrap()
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The example in a temporary directory with its design text and specification rewritten, and
/// `components` appended to its part declarations.
fn mutated(
    design: impl Fn(String) -> String,
    spec: impl Fn(&mut Value),
    components: &str,
) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    copy_dir(&example(), temp.path());
    let text = fs::read_to_string(temp.path().join("design.v")).unwrap();
    fs::write(temp.path().join("design.v"), design(text)).unwrap();
    let mut text = fs::read_to_string(temp.path().join("components.v")).unwrap();
    text.push_str(components);
    fs::write(temp.path().join("components.v"), text).unwrap();
    let mut value = spec_value();
    spec(&mut value);
    fs::write(
        temp.path().join("spec.json"),
        serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();
    let mut value: Value =
        serde_json::from_str(&fs::read_to_string(temp.path().join("design.json")).unwrap())
            .unwrap();
    value["specifications"] = json!(["spec.json"]);
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();
    temp
}

fn with_spec(spec: impl Fn(&mut Value)) -> tempfile::TempDir {
    mutated(|d| d, spec, "")
}

#[derive(Debug)]
struct PolarityModel {
    archive: tempfile::TempDir,
    seal: fabric_engine::model_store::Seal,
    fabric: fabric_model::FabricDef,
    optical_budgets: OpticalBudgets,
    stored: fabric_engine::model_store::StoredModel,
}

fn compile_path(entry: &Path, mode: ConstraintMode) -> anyhow::Result<PolarityModel> {
    use fabric_engine::model_store::physical;
    let archive = tempfile::tempdir()?;
    let built = physical::build_archive(entry, archive.path(), mode, false)?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    let fabric = stored.fabric()?;
    let optical_budgets = stored.optical_budgets()?;
    Ok(PolarityModel {
        archive,
        seal: built.seal,
        fabric,
        optical_budgets,
        stored,
    })
}

fn compile_in(dir: &tempfile::TempDir, mode: ConstraintMode) -> anyhow::Result<PolarityModel> {
    compile_path(&dir.path().join("design.v"), mode)
}

fn compile_example() -> PolarityModel {
    compile_path(&example().join("design.v"), ConstraintMode::Strict).unwrap()
}

fn component<'a>(spec: &'a mut Value, name: &str) -> &'a mut Value {
    let id = format!("lane-shuffle.{name}.v1");
    spec["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("component {id}"))
}

fn mode_of<'a>(spec: &'a mut Value, name: &str, mode: &str) -> &'a mut Value {
    component(spec, name)["modes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|m| m["id"] == mode)
        .unwrap()
}

/// A copy of component `name` stored as `new_name` and edited by `edit`.
fn add_variant(spec: &mut Value, name: &str, new_name: &str, edit: impl Fn(&mut Value)) {
    let mut copy = component(spec, name).clone();
    copy["id"] = json!(format!("lane-shuffle.{new_name}.v1"));
    edit(&mut copy);
    spec["components"].as_array_mut().unwrap().push(copy);
}

/// Declare the part module `module` of specification `new_name`, with `ports`.
fn declare(module: &str, new_name: &str, params: &str, ports: &str) -> String {
    format!(
        "(* blackbox, rt_spec=\"lane-shuffle.{new_name}.v1\" *)\nmodule {module} {params}({ports}); endmodule\n"
    )
}

const CASSETTE: &str = "ls_cassette cassette(.front(trunks[k*4+:4]),.back(lanes));";
const TRUNK: &str =
    "ls_lane_cable #(.LENGTH_MM(400000)) trunk(.a(back[j*4+:4]),.b(far[u*16+j*4+:4]));";
const DUPLEX_START: &str = "ls_duplex #(.LENGTH_MM(5000)) cable(";
const CASSETTE_TRAY_HEADER: &str = "module ls_cassette_tray #(parameter POPULATED=4)";
const CASSETTE_TRAY_INSTANCE: &str = "ls_cassette_tray #(.POPULATED(TRUNKS)) tray(";

/// `design` with the one occurrence of `from` replaced by `to`. The edit must apply: a design
/// that changed shape under a mutation is an error here, never a silently unchanged design.
fn replace_once(design: &str, from: &str, to: &str) -> String {
    assert_eq!(
        design.matches(from).count(),
        1,
        "the design text no longer has exactly one `{from}`; the mutation would not apply"
    );
    design.replacen(from, to, 1)
}

/// The cassette tray of end-of-row part `u` is told, by a parameter `ALT_SLOT`, which of its
/// slots is the odd one (every other cassette tray gets -1); the tray body then edits the
/// statement `start` of slot `ALT_SLOT`, and of fiber `fiber` when given.
fn in_cassette_tray(
    design: &str,
    (u, slot, fiber): (usize, usize, Option<usize>),
    (start, module, alt_module): (&str, &str, &str),
) -> String {
    let design = replace_once(
        design,
        CASSETTE_TRAY_HEADER,
        "module ls_cassette_tray #(parameter POPULATED=4, parameter ALT_SLOT=-1)",
    );
    let design = replace_once(
        &design,
        CASSETTE_TRAY_INSTANCE,
        &format!("ls_cassette_tray #(.POPULATED(TRUNKS), .ALT_SLOT(u=={u} ? {slot} : -1)) tray("),
    );
    let cond = match fiber {
        Some(i) => format!("k==ALT_SLOT && i=={i}"),
        None => "k==ALT_SLOT".to_string(),
    };
    one_instance(&design, start, module, alt_module, &cond)
}

/// Replace one statement of the design (from `start` to the next `);`) by `alt` where `cond`
/// holds, keeping it elsewhere. `alt` is the statement with its module renamed.
fn one_instance(design: &str, start: &str, module: &str, alt_module: &str, cond: &str) -> String {
    assert_eq!(
        design.matches(start).count(),
        1,
        "the design text no longer has exactly one `{start}`; the mutation would not apply"
    );
    let at = design.find(start).unwrap();
    let end = at + design[at..].find(");").unwrap() + 2;
    let statement = &design[at..end];
    assert!(
        statement.contains(module),
        "`{module}` not in `{statement}`"
    );
    let alternative = statement.replacen(module, alt_module, 1);
    format!(
        "{}if ({cond}) begin:alt {alternative} end else begin:std {statement} end{}",
        &design[..at],
        &design[end..]
    )
}

/// The cassette of the end-of-row part `u` trunk `j` is the variant `ls_cassette_x`.
fn cassette_x(u: usize, j: usize) -> impl Fn(String) -> String {
    move |design| {
        in_cassette_tray(
            &design,
            (u, j, None),
            (CASSETTE, "ls_cassette", "ls_cassette_x"),
        )
    }
}

fn trunk_x(u: usize, j: usize) -> impl Fn(String) -> String {
    move |design| {
        one_instance(
            &design,
            TRUNK,
            "ls_lane_cable",
            "ls_lane_cable_x",
            &format!("u=={u} && j=={j}"),
        )
    }
}

fn duplex_x(u: usize, j: usize, k: usize) -> impl Fn(String) -> String {
    move |design| {
        in_cassette_tray(
            &design,
            (u, j, Some(k)),
            (DUPLEX_START, "ls_duplex", "ls_duplex_x"),
        )
    }
}

const CASSETTE_X: &str = "(* blackbox, rt_spec=\"lane-shuffle.cassette-x.v1\" *)\nmodule ls_cassette_x(inout wire [3:0] front, inout wire [3:0] back); endmodule\n";
const TRUNK_X: &str = "(* blackbox, rt_spec=\"lane-shuffle.lane-cable-x.v1\" *)\nmodule ls_lane_cable_x #(parameter LENGTH_MM=3000)(inout wire [3:0] a,b); endmodule\n";
const DUPLEX_X: &str = "(* blackbox, rt_spec=\"lane-shuffle.duplex-x.v1\" *)\nmodule ls_duplex_x #(parameter LENGTH_MM=3000)(inout wire a,b); endmodule\n";

fn from_leaf(budgets: &OpticalBudgets) -> Vec<&OpticalClass> {
    budgets
        .classes
        .iter()
        .filter(|c| c.from.specification == "lane-shuffle.leaf.v1")
        .collect()
}

fn only_leaf_class(budgets: &OpticalBudgets) -> &OpticalClass {
    let classes = from_leaf(budgets);
    assert_eq!(classes.len(), 1, "one leaf to spine class: {classes:#?}");
    classes[0]
}

fn nic_class(budgets: &OpticalBudgets) -> &OpticalClass {
    let found: Vec<_> = budgets
        .classes
        .iter()
        .filter(|c| c.from.specification == "lane-shuffle.computer.v1")
        .collect();
    assert_eq!(found.len(), 1, "one computer to leaf class");
    found[0]
}

fn error_of(dir: &tempfile::TempDir) -> String {
    format!("{:#}", compile_in(dir, ConstraintMode::Strict).unwrap_err())
}

// ---- The proof design ----

#[test]
fn all_32_leaf_to_spine_links_have_the_right_fiber_and_the_right_polarity() {
    let compiled = compile_example();
    let budgets = &compiled.optical_budgets;
    assert_eq!(budgets.constraints, ConstraintMode::Strict);
    let class = only_leaf_class(budgets);
    assert_eq!(class.links as usize, LEAVES * UPLINKS * 4);
    assert_eq!(class.fiber, FiberState::Matched);
    assert!(class.fiber_mismatches.is_empty());
    assert_eq!(class.worst_grade, Some(FiberGrade::Os2));
    assert_eq!(class.polarity, PolarityState::Correct);
    // The loss and reach verdict is the one it was: the new facts do not change it.
    assert_eq!(class.state, LinkState::WithinBudget);
    assert!(class.unstated.is_empty(), "{:?}", class.unstated);
    // Nothing is a finding.
    assert_eq!(budgets.findings().count(), 0);
    // The computer to leaf links state none of the new facts: unknown for both, and listed.
    let nic = nic_class(budgets);
    assert_eq!(nic.fiber, FiberState::Unknown);
    assert_eq!(nic.polarity, PolarityState::Unknown);
    assert!(nic.polarity_walk.is_none());
    for term in ["fiber", "polarity", "fiber_type"] {
        assert!(
            nic.unstated.iter().any(|u| u.term == term),
            "{term} in {:?}",
            nic.unstated
        );
    }
}

/// The least walked link of the class: `plane/halls[H]/spines[S]/spine/pK -> plane/leaves[L]/leaf/uU_Y`
/// (the walk starts at the end the route validation traces from); its leaf, uplink and lane.
fn named_link(class: &OpticalClass) -> (usize, usize, usize) {
    let leaf_end = class
        .worst_link
        .split(" -> ")
        .find(|end| end.contains("/leaf/u"))
        .unwrap_or_else(|| panic!("{}", class.worst_link));
    let number = |after: &str, text: &str| -> usize {
        let rest = &text[text.find(after).unwrap() + after.len()..];
        rest.chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap()
    };
    let leaf = number("leaves[", leaf_end);
    let uplink = number("/leaf/u", leaf_end);
    let lane = number(&format!("/leaf/u{uplink}_"), leaf_end);
    (leaf, uplink, lane)
}

#[test]
fn the_position_at_each_step_of_the_named_link_is_the_closed_form() {
    let compiled = compile_example();
    let class = only_leaf_class(&compiled.optical_budgets);
    let (leaf, _uplink, lane) = named_link(class);
    let walk = class.polarity_walk.as_ref().unwrap();
    assert_eq!(walk.lane as usize, lane);
    assert!(walk.fault.is_none());
    // Five steps: patch, shuffle part, trunk, cassette, single-lane cable.
    let (tx, rx) = (lane as u16, 8 + lane as u16);
    let crossed = |from: u16| -> u16 {
        // The shuffle part crosses its fiber: transmit lands on the back lane's receive position
        // and receive on its transmit position, the back lane being the leaf's index.
        if from == tx {
            8 + leaf as u16
        } else {
            leaf as u16
        }
    };
    assert_eq!(
        walk.transmit,
        [tx, tx, crossed(tx), crossed(tx), 1, 1],
        "the leaf's transmit position"
    );
    assert_eq!(
        walk.receive,
        [rx, rx, crossed(rx), crossed(rx), 0, 0],
        "the leaf's receive position"
    );
    // Each step's stated map.
    let maps: Vec<_> = walk.maps.iter().map(|m| m.map.as_str()).collect();
    assert_eq!(
        maps,
        [
            "type_a",
            "front key_up_key_down, fiber_map crossed, back key_up_key_down",
            "type_a",
            "front key_up_key_down, fiber_map straight, back key_up_key_down",
            "type_a",
        ]
    );
}

#[test]
fn the_composition_of_the_closed_form_holds_for_every_leaf_and_lane() {
    // The same path as pure position maps, for every leaf l and lane y of the quad, without the
    // engine: patch (type A), shuffle (keep, crossed, keep), trunk (type A), cassette (keep,
    // straight, keep), duplex cord (type A).
    use fabric_model::connector_geometry::{standard_connector_profile, ConnectorType};
    use fabric_model::PolarityType;
    let mpo12 = standard_connector_profile(ConnectorType::Mpo12).unwrap();
    let lc = standard_connector_profile(ConnectorType::LcDuplex).unwrap();
    for leaf in 0..LEAVES {
        for lane in 0..4 {
            let cable = |profile, lane_in, lane_out| Hop::Cable {
                polarity: Some(PolarityType::TypeA),
                entry: profile,
                exit: profile,
                lane_in,
                lane_out,
            };
            // The shuffle part maps lane `lane` of front face `leaf` to lane `leaf` of the back
            // face `(leaf + lane) mod 4`; the cassette's lane `leaf` is the single-lane cable.
            let hops = [
                cable(&mpo12, lane, lane),
                Hop::Panel {
                    entry: &mpo12,
                    exit: &mpo12,
                    lane_in: lane,
                    lane_out: leaf,
                    adapter_in: Some(FaceAdapter::KeyUpKeyDown),
                    adapter_out: Some(FaceAdapter::KeyUpKeyDown),
                    map: Some(FiberMap::Crossed),
                },
                cable(&mpo12, leaf, leaf),
                Hop::Panel {
                    entry: &mpo12,
                    exit: &lc,
                    lane_in: leaf,
                    lane_out: 0,
                    adapter_in: Some(FaceAdapter::KeyUpKeyDown),
                    adapter_out: Some(FaceAdapter::KeyUpKeyDown),
                    map: Some(FiberMap::Straight),
                },
                cable(&lc, 0, 0),
            ];
            let walk = polarity::trace(&mpo12, lane, &hops).unwrap();
            assert!(walk.fault.is_none(), "leaf {leaf} lane {lane}");
            let (tx, rx, back) = (lane as u16, 8 + lane as u16, leaf as u16);
            assert_eq!(walk.transmit, [tx, tx, 8 + back, 8 + back, 1, 1]);
            assert_eq!(walk.receive, [rx, rx, back, back, 0, 0]);
        }
    }
}

// ---- Refusals when the specification is bound to a design ----

#[test]
fn a_named_type_that_moves_lanes_is_refused_naming_the_cable_the_type_and_the_lanes() {
    for (polarity, lanes) in [
        ("type_b", "lane 0 to lane 3"),
        ("type_c", "lane 0 to lane 1"),
    ] {
        let temp = with_spec(|s| {
            component(s, "lane-cable")["cable"]["polarity"] = json!(polarity);
        });
        let error = error_of(&temp);
        assert!(error.contains("cable plane/"), "{error}");
        assert!(error.contains(polarity), "{error}");
        assert!(error.contains(lanes), "{error}");
        assert!(error.contains("lane map"), "{error}");
        // The same refusal under warn: it is not an assessment, it is the lane map of the cable.
        assert!(compile_in(&temp, ConstraintMode::Warn).is_err());
    }
}

#[test]
fn type_c_is_refused_on_a_duplex_cord_when_the_specification_reads() {
    let temp = with_spec(|s| {
        component(s, "duplex")["cable"]["polarity"] = json!("type_c");
    });
    let error = error_of(&temp);
    assert!(error.contains("2-position"), "{error}");
    assert!(error.contains("type_c"), "{error}");
}

// ---- Polarity findings ----

fn strict_and_warn(dir: &tempfile::TempDir) -> (String, PolarityModel) {
    let error = error_of(dir);
    let compiled = compile_in(dir, ConstraintMode::Warn).unwrap();
    assert_eq!(compiled.optical_budgets.constraints, ConstraintMode::Warn);
    (error, compiled)
}

#[test]
fn the_shuffle_part_fiber_map_flipped_makes_every_link_wrong() {
    let temp = with_spec(|s| {
        component(s, "shuffle")["panel"]["fiber_map"] = json!("straight");
    });
    let (error, compiled) = strict_and_warn(&temp);
    assert!(error.contains("wrong polarity"), "{error}");
    assert!(error.contains("--constraints warn"), "{error}");
    let class = only_leaf_class(&compiled.optical_budgets);
    assert_eq!(class.links, 32);
    assert_eq!(class.polarity, PolarityState::Wrong);
    // Light from the leaf's transmitter reaches the spine's transmitter: the transmitter meets a
    // transmitter at the far end (the last step), and so does the receive direction.
    let fault = class
        .polarity_walk
        .as_ref()
        .unwrap()
        .fault
        .as_ref()
        .unwrap();
    assert_eq!(fault.direction, PolarityDirection::Transmit);
    assert_eq!(fault.kind, PolarityFaultKind::TransmitterMeetsTransmitter);
    assert_eq!(fault.step, 4);
    // The fiber and the loss verdicts are unchanged; the warning names the link and the maps.
    assert_eq!(class.fiber, FiberState::Matched);
    assert_eq!(class.state, LinkState::WithinBudget);
    let message = class.polarity_message();
    assert!(
        message.contains("the transmitter meets a transmitter"),
        "{message}"
    );
    assert!(message.contains("fiber_map straight"), "{message}");
    assert!(message.contains(&class.worst_link), "{message}");
}

#[test]
fn one_cassette_flipped_makes_exactly_the_four_lanes_of_its_trunk_wrong() {
    let (u, j) = (0usize, 2usize);
    let temp = mutated(
        cassette_x(u, j),
        |s| {
            add_variant(s, "cassette", "cassette-x", |c| {
                c["panel"]["fiber_map"] = json!("crossed");
            })
        },
        CASSETTE_X,
    );
    let (error, compiled) = strict_and_warn(&temp);
    assert!(error.contains("wrong polarity"), "{error}");
    assert!(error.contains("lane-shuffle.cassette-x.v1"), "{error}");
    let classes = from_leaf(&compiled.optical_budgets);
    assert_eq!(classes.len(), 2, "{classes:#?}");
    let wrong: Vec<_> = classes
        .iter()
        .filter(|c| c.polarity == PolarityState::Wrong)
        .collect();
    let correct: Vec<_> = classes
        .iter()
        .filter(|c| c.polarity == PolarityState::Correct)
        .collect();
    assert_eq!((wrong.len(), correct.len()), (1, 1));
    // The trunk carries one lane of each of the four leaves: 4 of the 32.
    assert_eq!(wrong[0].links, 4);
    assert_eq!(correct[0].links, 28);
    // The finding names the cassette step, and the link is one of the trunk's four, by the closed
    // form: leaf l, uplink u, lane y = (j - l) mod 4, to spine (2u + j/2 + C*l) mod SPINES of
    // hall j mod 2, port l.
    let fault = wrong[0]
        .polarity_walk
        .as_ref()
        .unwrap()
        .fault
        .as_ref()
        .unwrap();
    assert_eq!(fault.step, 4);
    let carried: Vec<(String, String)> = (0..LEAVES)
        .map(|l| {
            let y = (j + 4 - l) % 4;
            (
                format!("plane/leaves[{l}]/leaf/u{u}_{y}"),
                format!(
                    "plane/halls[{}]/spines[{}]/spine/p{l}",
                    j % 2,
                    (2 * u + j / 2 + C * l) % SPINES
                ),
            )
        })
        .collect();
    let ends: Vec<&str> = wrong[0].worst_link.split(" -> ").collect();
    assert!(
        carried
            .iter()
            .any(|(a, b)| (a == ends[0] && b == ends[1]) || (a == ends[1] && b == ends[0])),
        "{} is one of {carried:?}",
        wrong[0].worst_link
    );
    // The maps of the finding show the cassette's step as the one that differs.
    let maps = &wrong[0].polarity_walk.as_ref().unwrap().maps;
    assert!(maps[3].map.contains("fiber_map crossed"), "{maps:?}");
    assert_eq!(maps[3].component, "lane-shuffle.cassette-x.v1");
}

#[test]
fn a_duplex_cord_crossed_makes_exactly_its_one_lane_wrong() {
    let temp = mutated(
        duplex_x(0, 2, 1),
        |s| {
            add_variant(s, "duplex", "duplex-x", |c| {
                c["cable"]["polarity"] = json!("type_b");
            })
        },
        DUPLEX_X,
    );
    let (error, compiled) = strict_and_warn(&temp);
    assert!(error.contains("lane-shuffle.duplex-x.v1"), "{error}");
    let classes = from_leaf(&compiled.optical_budgets);
    let wrong: Vec<_> = classes
        .iter()
        .filter(|c| c.polarity == PolarityState::Wrong)
        .collect();
    assert_eq!(wrong.len(), 1);
    assert_eq!(wrong[0].links, 1);
    assert_eq!(
        classes
            .iter()
            .filter(|c| c.polarity == PolarityState::Correct)
            .map(|c| c.links)
            .sum::<u64>(),
        31
    );
    // Two crossings (the shuffle part's and the cord's) leave the transmitter on a transmitter.
    let fault = wrong[0]
        .polarity_walk
        .as_ref()
        .unwrap()
        .fault
        .as_ref()
        .unwrap();
    assert_eq!(fault.kind, PolarityFaultKind::TransmitterMeetsTransmitter);
}

#[test]
fn a_reversing_adapter_on_a_four_lane_face_leaves_the_lane_at_the_named_step() {
    // Key-up to key-up on the cassette's MPO face reverses the 12 positions: lane `l` lands on
    // the position of another lane (`11 - p`), which no cable or part of this design can undo.
    let temp = with_spec(|s| {
        component(s, "cassette")["panel"]["face_adapter"]["front"] = json!("key_up_key_up");
    });
    let (_, compiled) = strict_and_warn(&temp);
    let class = only_leaf_class(&compiled.optical_budgets);
    assert_eq!(class.polarity, PolarityState::Wrong);
    let fault = class
        .polarity_walk
        .as_ref()
        .unwrap()
        .fault
        .as_ref()
        .unwrap();
    assert_eq!(fault.kind, PolarityFaultKind::WrongLane);
    assert_eq!(fault.step, 3, "the cassette");
    assert!(class
        .polarity_message()
        .contains("the position leaves its lane"));
}

// ---- Fiber type findings ----

#[test]
fn a_multimode_cord_on_the_single_mode_path_is_the_type_mismatch_naming_that_cord() {
    let temp = mutated(
        duplex_x(1, 3, 2),
        |s| {
            add_variant(s, "duplex", "duplex-x", |c| {
                c["cable"]["fiber"] = json!({"type": "multimode", "grade": "om4"});
            })
        },
        DUPLEX_X,
    );
    let (error, compiled) = strict_and_warn(&temp);
    assert!(error.contains("wrong fiber type"), "{error}");
    assert!(error.contains("lane-shuffle.duplex-x.v1"), "{error}");
    assert!(error.contains("multimode"), "{error}");
    assert!(error.contains("single_mode"), "{error}");
    let classes = from_leaf(&compiled.optical_budgets);
    let bad: Vec<_> = classes
        .iter()
        .filter(|c| c.fiber == FiberState::Mismatch)
        .collect();
    assert_eq!(bad.len(), 1, "{classes:#?}");
    assert_eq!(bad[0].links, 1);
    assert_eq!(
        classes
            .iter()
            .filter(|c| c.fiber == FiberState::Matched)
            .map(|c| c.links)
            .sum::<u64>(),
        31
    );
    let mismatch = &bad[0].fiber_mismatches;
    assert_eq!(mismatch.len(), 2, "against each end: {mismatch:?}");
    for m in mismatch {
        assert_eq!(m.component, "lane-shuffle.duplex-x.v1");
        assert_eq!(m.step, Some(4));
        assert_eq!(m.found, FiberType::Multimode);
        assert_eq!(m.expected, FiberType::SingleMode);
    }
    // The loss verdict and the polarity are not touched by the type.
    assert_eq!(bad[0].polarity, PolarityState::Correct);
    assert_eq!(bad[0].state, LinkState::WithinBudget);
}

#[test]
fn two_ends_that_require_different_fiber_types_are_a_mismatch() {
    let temp = with_spec(|s| {
        mode_of(s, "spine", "eth100")["fiber_type"] = json!("multimode");
    });
    let (error, compiled) = strict_and_warn(&temp);
    assert!(error.contains("wrong fiber type"), "{error}");
    let class = only_leaf_class(&compiled.optical_budgets);
    assert_eq!(class.fiber, FiberState::Mismatch);
    // Every cable and part is single-mode: each differs from the spine, and the ends differ.
    assert!(class
        .fiber_mismatches
        .iter()
        .any(|m| m.step.is_none() && m.component == "lane-shuffle.spine.v1 mode eth100"));
    assert!(class.fiber_mismatches.iter().any(|m| m.step == Some(1)));
}

// ---- Reach depends on the worst grade on the path ----

/// The proof design with multimode optics, by-grade reach, and every cable and part of `grade`.
fn multimode(grade: &'static str) -> impl Fn(&mut Value) {
    move |s| {
        let by_grade = json!({"by_grade": {
            "om3": {"value": {"literal": 70}, "unit": "meters"},
            "om4": {"value": {"literal": 100000}, "unit": "millimeters"}
        }});
        for name in ["leaf", "spine"] {
            let mode = mode_of(s, name, "eth100");
            mode["fiber_type"] = json!("multimode");
            mode["reach"] = by_grade.clone();
        }
        for name in ["duplex", "lane-cable"] {
            component(s, name)["cable"]["fiber"] = json!({"type": "multimode", "grade": grade});
        }
        for name in ["shuffle", "cassette"] {
            component(s, name)["panel"]["fiber"] = json!({"type": "multimode", "grade": grade});
        }
    }
}

/// A trunk of `mm` millimeters: 2 m + `mm` + 5 m is the length of a lane.
fn trunk_of(mm: u64) -> impl Fn(String) -> String {
    move |design| {
        let from = "LENGTH_MM(400000)) trunk(";
        assert!(design.contains(from), "no trunk of 400000 mm in the design");
        design.replace(from, &format!("LENGTH_MM({mm})) trunk("))
    }
}

const TRUNK_80_M: u64 = 80_000;
/// 2 m patch + 80 m trunk + 5 m cord.
const LANE_NM: u64 = 87_000_000_000;

#[test]
fn a_multimode_path_is_within_reach_on_om4_and_over_it_on_om3_by_the_exact_shortfall() {
    // OM4: reach 100 m, length 87 m: 13 m of margin.
    let temp = mutated(trunk_of(TRUNK_80_M), multimode("om4"), "");
    let compiled = compile_in(&temp, ConstraintMode::Strict).unwrap();
    let class = only_leaf_class(&compiled.optical_budgets);
    assert_eq!(class.fiber, FiberState::Matched);
    assert_eq!(class.worst_grade, Some(FiberGrade::Om4));
    assert_eq!(class.length_nm, LANE_NM);
    assert_eq!(class.reach_nm, Some(100_000_000_000));
    assert_eq!(class.reach_margin_nm, Some(13_000_000_000));
    assert_eq!(class.state, LinkState::WithinBudget);
    // OM3: reach 70 m, the same 87 m: 17 m over.
    let temp = mutated(trunk_of(TRUNK_80_M), multimode("om3"), "");
    let (error, compiled) = strict_and_warn(&temp);
    assert!(error.contains("exceeds the reach"), "{error}");
    assert!(error.contains("by 17.000 m"), "{error}");
    let class = only_leaf_class(&compiled.optical_budgets);
    assert_eq!(class.worst_grade, Some(FiberGrade::Om3));
    assert_eq!(class.state, LinkState::OverBudget);
    assert_eq!(class.reach_nm, Some(70_000_000_000));
    assert_eq!(class.reach_margin_nm, Some(-17_000_000_000));
    // The type matches throughout; only the reach, by its grade, is over.
    assert_eq!(class.fiber, FiberState::Matched);
}

#[test]
fn one_om3_cord_on_an_om4_path_makes_the_worst_grade_om3_for_its_link() {
    let temp = mutated(
        |d| duplex_x(0, 0, 0)(trunk_of(TRUNK_80_M)(d)),
        |s| {
            multimode("om4")(s);
            add_variant(s, "duplex", "duplex-x", |c| {
                c["cable"]["fiber"] = json!({"type": "multimode", "grade": "om3"});
            })
        },
        DUPLEX_X,
    );
    let (error, compiled) = strict_and_warn(&temp);
    assert!(error.contains("exceeds the reach"), "{error}");
    let classes = from_leaf(&compiled.optical_budgets);
    assert_eq!(classes.len(), 2, "{classes:#?}");
    let over: Vec<_> = classes
        .iter()
        .filter(|c| c.state == LinkState::OverBudget)
        .collect();
    assert_eq!(over.len(), 1);
    assert_eq!(over[0].links, 1);
    assert_eq!(over[0].worst_grade, Some(FiberGrade::Om3));
    assert_eq!(over[0].reach_margin_nm, Some(-17_000_000_000));
    let others: Vec<_> = classes
        .iter()
        .filter(|c| c.state == LinkState::WithinBudget)
        .collect();
    assert_eq!(others.len(), 1);
    assert_eq!(others[0].links, 31);
    assert_eq!(others[0].worst_grade, Some(FiberGrade::Om4));
    assert_eq!(others[0].reach_margin_nm, Some(13_000_000_000));
}

#[test]
fn a_grade_missing_from_the_reach_or_from_a_part_leaves_the_reach_unknown() {
    // The leaf states no reach for OM4: its end is unknown, never passing.
    let temp = mutated(
        trunk_of(TRUNK_80_M),
        |s| {
            multimode("om4")(s);
            mode_of(s, "leaf", "eth100")["reach"] = json!({"by_grade": {
                "om3": {"value": {"literal": 70}, "unit": "meters"}
            }});
        },
        "",
    );
    let compiled = compile_in(&temp, ConstraintMode::Strict).unwrap();
    let class = only_leaf_class(&compiled.optical_budgets);
    assert_eq!(class.state, LinkState::Unknown);
    assert_eq!(class.reach_margin_nm, None);
    assert!(class
        .unstated
        .iter()
        .any(|u| { u.term == "reach_om4" && u.component == "lane-shuffle.leaf.v1 mode eth100" }));
    // A single-mode cable that states no grade: the worst grade is unknown, so a by-grade reach
    // is unknown, and the type still matches.
    let temp = mutated(
        trunk_of(TRUNK_80_M),
        |s| {
            for name in ["leaf", "spine"] {
                let mode = mode_of(s, name, "eth100");
                mode["fiber_type"] = json!("single_mode");
                mode["reach"] = json!({"by_grade": {
                    "os2": {"value": {"literal": 500}, "unit": "meters"}
                }});
            }
            for name in ["duplex", "lane-cable"] {
                component(s, name)["cable"]["fiber"] = json!({"type": "single_mode"});
            }
            for name in ["shuffle", "cassette"] {
                component(s, name)["panel"]["fiber"] =
                    json!({"type": "single_mode", "grade": "os2"});
            }
        },
        "",
    );
    let compiled = compile_in(&temp, ConstraintMode::Strict).unwrap();
    let class = only_leaf_class(&compiled.optical_budgets);
    assert_eq!(class.fiber, FiberState::Matched);
    assert_eq!(class.worst_grade, None);
    assert_eq!(class.state, LinkState::Unknown);
    assert!(class.unstated.iter().any(|u| u.term == "grade"));
}

// ---- Unknown is never a pass and never a failure ----

#[test]
fn removing_one_fact_makes_exactly_the_affected_aspect_unknown_and_the_build_succeeds() {
    type Edit = fn(&mut Value);
    // (what, edit, fiber unknown, polarity unknown, the unstated term and its component)
    let cases: Vec<(&str, Edit, bool, bool, &str, &str)> = vec![
        (
            "the patch and trunk polarity",
            |s| {
                component(s, "lane-cable")["cable"]
                    .as_object_mut()
                    .unwrap()
                    .remove("polarity");
            },
            false,
            true,
            "lane-shuffle.lane-cable.v1",
            "polarity",
        ),
        (
            "the single-lane cable polarity",
            |s| {
                component(s, "duplex")["cable"]
                    .as_object_mut()
                    .unwrap()
                    .remove("polarity");
            },
            false,
            true,
            "lane-shuffle.duplex.v1",
            "polarity",
        ),
        (
            "the shuffle part's back adapter",
            |s| {
                component(s, "shuffle")["panel"]["face_adapter"]
                    .as_object_mut()
                    .unwrap()
                    .remove("back");
            },
            false,
            true,
            "lane-shuffle.shuffle.v1",
            "face_adapter",
        ),
        (
            "the cassette's adapters",
            |s| {
                component(s, "cassette")["panel"]
                    .as_object_mut()
                    .unwrap()
                    .remove("face_adapter");
            },
            false,
            true,
            "lane-shuffle.cassette.v1",
            "face_adapter",
        ),
        (
            "the shuffle part's fiber map",
            |s| {
                component(s, "shuffle")["panel"]
                    .as_object_mut()
                    .unwrap()
                    .remove("fiber_map");
            },
            false,
            true,
            "lane-shuffle.shuffle.v1",
            "fiber_map",
        ),
        (
            "the patch and trunk fiber",
            |s| {
                component(s, "lane-cable")["cable"]
                    .as_object_mut()
                    .unwrap()
                    .remove("fiber");
            },
            true,
            false,
            "lane-shuffle.lane-cable.v1",
            "fiber",
        ),
        (
            "the cassette's fiber",
            |s| {
                component(s, "cassette")["panel"]
                    .as_object_mut()
                    .unwrap()
                    .remove("fiber");
            },
            true,
            false,
            "lane-shuffle.cassette.v1",
            "fiber",
        ),
        (
            "the leaf's required fiber type",
            |s| {
                mode_of(s, "leaf", "eth100")
                    .as_object_mut()
                    .unwrap()
                    .remove("fiber_type");
            },
            true,
            false,
            "lane-shuffle.leaf.v1 mode eth100",
            "fiber_type",
        ),
        (
            "the spine's required fiber type",
            |s| {
                mode_of(s, "spine", "eth100")
                    .as_object_mut()
                    .unwrap()
                    .remove("fiber_type");
            },
            true,
            false,
            "lane-shuffle.spine.v1 mode eth100",
            "fiber_type",
        ),
    ];
    let base = compile_example();
    let base_nic = nic_class(&base.optical_budgets).clone();
    for (what, edit, fiber_unknown, polarity_unknown, component, term) in cases {
        let temp = with_spec(edit);
        for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
            let compiled = compile_in(&temp, mode).unwrap_or_else(|e| panic!("{what}: {e:#}"));
            let class = only_leaf_class(&compiled.optical_budgets);
            assert_eq!(class.links, 32, "{what}");
            assert_eq!(
                class.fiber,
                if fiber_unknown {
                    FiberState::Unknown
                } else {
                    FiberState::Matched
                },
                "{what}"
            );
            assert_eq!(
                class.polarity,
                if polarity_unknown {
                    PolarityState::Unknown
                } else {
                    PolarityState::Correct
                },
                "{what}"
            );
            assert!(
                class
                    .unstated
                    .iter()
                    .any(|u| u.component == component && u.term == term),
                "{what}: {component} {term} in {:?}",
                class.unstated
            );
            // Never a finding, and the loss verdict is the one it was.
            assert_eq!(compiled.optical_budgets.findings().count(), 0, "{what}");
            assert_eq!(class.state, LinkState::WithinBudget, "{what}");
            assert!(polarity_unknown == class.polarity_walk.is_none(), "{what}");
            // The links that do not cross the part are untouched.
            assert_eq!(nic_class(&compiled.optical_budgets), &base_nic, "{what}");
        }
    }
}

// ---- A design that states none of the new facts builds as before ----

#[test]
fn a_design_that_states_none_of_the_new_facts_builds_with_its_links_unknown_for_them() {
    let temp = with_spec(|s| {
        for name in ["duplex", "lane-cable"] {
            let cable = component(s, name)["cable"].as_object_mut().unwrap();
            cable.remove("fiber");
            cable.remove("polarity");
        }
        for name in ["shuffle", "cassette"] {
            let panel = component(s, name)["panel"].as_object_mut().unwrap();
            for key in ["fiber", "face_adapter", "fiber_map"] {
                panel.remove(key);
            }
        }
        for name in ["leaf", "spine"] {
            mode_of(s, name, "eth100")
                .as_object_mut()
                .unwrap()
                .remove("fiber_type");
        }
    });
    for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
        let compiled = compile_in(&temp, mode).unwrap();
        let class = only_leaf_class(&compiled.optical_budgets);
        assert_eq!(class.state, LinkState::WithinBudget);
        assert_eq!(class.fiber, FiberState::Unknown);
        assert_eq!(class.polarity, PolarityState::Unknown);
        assert_eq!(class.links, 32);
        assert_eq!(compiled.optical_budgets.findings().count(), 0);
    }
}

// ---- strict, warn and reload ----

#[test]
fn a_model_with_a_polarity_or_fiber_finding_reloads_under_warn_and_a_tampered_one_is_refused() {
    use fabric_engine::{
        model_store::{self, physical},
        term_graph::producer_fact,
    };

    let temp = with_spec(|s| {
        component(s, "shuffle")["panel"]["fiber_map"] = json!("straight");
    });
    let compiled = compile_in(&temp, ConstraintMode::Warn).unwrap();
    let optical = producer_fact(&compiled.stored, "optical_budgets")
        .unwrap()
        .expect("optical_budgets fact");
    assert_eq!(optical["constraints"], "warn");
    let (_, db) = physical::open_archive(compiled.archive.path()).unwrap();
    let reopened = physical::load_primary(&db).unwrap();
    assert_eq!(
        reopened.optical_budgets().unwrap(),
        compiled.optical_budgets
    );
    let leaf = optical["classes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["from"]["specification"] == "lane-shuffle.leaf.v1")
        .unwrap();
    assert_eq!(leaf["polarity"], "wrong");
    assert_eq!(leaf["fiber"], "matched");

    // Replaying under Warn matches the seal; Strict refuses the polarity finding.
    let warn_replay = tempfile::tempdir().unwrap();
    assert_eq!(
        physical::rebuild_matching(
            &temp.path().join("design.v"),
            warn_replay.path(),
            ConstraintMode::Warn,
            &compiled.seal,
        )
        .unwrap(),
        compiled.seal
    );
    let strict_replay = tempfile::tempdir().unwrap();
    let error = format!(
        "{:#}",
        physical::rebuild_matching(
            &temp.path().join("design.v"),
            strict_replay.path(),
            ConstraintMode::Strict,
            &compiled.seal,
        )
        .unwrap_err()
    );
    assert!(error.contains("polarity"), "{error}");

    // Any byte tampering of the persisted SQLite snapshot fails sealed verification.
    let good = compile_example();
    let sqlite_path = good.archive.path().join(model_store::MODEL_FILE);
    let mut bytes = fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&sqlite_path, &bytes).unwrap();
    let tamper_err = format!(
        "{:#}",
        physical::open_sealed(&sqlite_path, &good.seal).unwrap_err()
    );
    assert!(tamper_err.contains("integrity mismatch"), "{tamper_err}");
}

#[test]
fn the_cable_polarity_is_filled_from_the_stated_type_and_never_guessed() {
    use fabric_model::PolarityType;
    // Unmutated: the cables that touch a passive part state a type, but the connection of a
    // passive path of several cables states none, and the computer links state none.
    let compiled = compile_example();
    assert!(compiled
        .fabric
        .connections
        .iter()
        .all(|c| c.polarity.is_none() || c.segment_cable_ids.len() == 1));
    assert!(compiled
        .fabric
        .connections
        .iter()
        .filter(|c| c.segment_cable_ids.len() > 1)
        .all(|c| c.polarity.is_none()));
    // The computer to leaf cable states a type: its connections carry it, and nothing else does
    // (the materialized cable is read in `physical_routes`' own test).
    let temp = with_spec(|s| {
        component(s, "fiber")["cable"]["polarity"] = json!("type_a");
    });
    let compiled = compile_in(&temp, ConstraintMode::Strict).unwrap();
    let stated: Vec<_> = compiled
        .fabric
        .connections
        .iter()
        .filter(|c| c.polarity.is_some())
        .collect();
    assert_eq!(stated.len(), LEAVES * 2, "one link per computer");
    assert!(stated
        .iter()
        .all(|c| c.polarity == Some(PolarityType::TypeA) && c.segment_cable_ids.len() == 1));
    // That link joins a whole 4-pair connector, which names no lane: its polarity is unknown,
    // however its cable is stated, and says so.
    let nic = nic_class(&compiled.optical_budgets);
    assert_eq!(nic.polarity, PolarityState::Unknown);
    assert!(nic.unstated.iter().any(|u| u.term == "lane"));
}
