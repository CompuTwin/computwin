#![cfg(feature = "verilog")]
//! The optical loss budget (RT-ARCH-817), verified by analysis on
//! `examples/designs/lane-shuffle-two-stage`: every link's loss, length and margins equal a closed
//! formula computed here from the values the specification states (read from it, never repeated),
//! and each fact, state and mode is exercised on a temporary copy of the design. No saved
//! expansion is read.
//!
//! The closed formula for a leaf to spine lane: patch cable, shuffle part (two mated pairs at the
//! Mpo12 loss and the internal loss), trunk, breakout cassette (a front Mpo12 pair, a back
//! LcDuplex pair and the internal loss), single-lane cable. A cable's loss is its length times its
//! attenuation rounded up to the next millidecibel; the budget and reach are the smaller of the
//! leaf's and the spine's.
use fabric_model::optical::{ConstraintMode, LinkState, OpticalBudgets, OpticalClass};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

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

/// The example in a temporary directory with its design text, constraints, specification and
/// manifest rewritten.
fn mutated(
    design: impl Fn(String) -> String,
    constraints: impl Fn(String) -> String,
    spec: impl Fn(&mut Value),
    manifest: impl Fn(&mut Value),
) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    copy_dir(&example(), temp.path());
    let text = fs::read_to_string(temp.path().join("design.v")).unwrap();
    fs::write(temp.path().join("design.v"), design(text)).unwrap();
    let text = fs::read_to_string(temp.path().join("constraints.tcl")).unwrap();
    fs::write(temp.path().join("constraints.tcl"), constraints(text)).unwrap();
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
    manifest(&mut value);
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();
    temp
}

fn with_spec(spec: impl Fn(&mut Value)) -> tempfile::TempDir {
    mutated(|d| d, |c| c, spec, |_| {})
}

fn with_design(design: impl Fn(String) -> String) -> tempfile::TempDir {
    mutated(design, |c| c, |_| {}, |_| {})
}

#[derive(Debug)]
struct OpticalModel {
    archive: tempfile::TempDir,
    seal: fabric_engine::model_store::Seal,
    optical_budgets: OpticalBudgets,
    resolution: fabric_engine::verilog_resolution::ResolutionEvidence,
    stored: fabric_engine::model_store::StoredModel,
}

fn compile_path(entry: &Path, mode: ConstraintMode) -> anyhow::Result<OpticalModel> {
    use fabric_engine::{model_store::physical, term_graph::producer_fact};
    let archive = tempfile::tempdir()?;
    let built = physical::build_archive(entry, archive.path(), mode, false)?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    let optical_budgets = stored.optical_budgets()?;
    let resolution = serde_json::from_value(
        producer_fact(&stored, "resolution")?.expect("resolution producer fact"),
    )?;
    Ok(OpticalModel {
        archive,
        seal: built.seal,
        optical_budgets,
        resolution,
        stored,
    })
}

fn compile_in(dir: &tempfile::TempDir, mode: ConstraintMode) -> anyhow::Result<OpticalModel> {
    compile_path(&dir.path().join("design.v"), mode)
}

fn compile_example() -> OpticalModel {
    compile_path(&example().join("design.v"), ConstraintMode::Strict).unwrap()
}

/// The component of the specification whose id is `lane-shuffle.<name>.v1`.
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

fn connector_mut<'a>(spec: &'a mut Value, id: &str) -> &'a mut Value {
    spec["connectors"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap()
}

// ---- The closed formula, from the specification's own values ----

fn literal(quantity: &Value) -> u64 {
    quantity["value"]["literal"].as_u64().unwrap()
}

/// `millimeters * 1e6 nm * attenuation mdB/km / 1e12 nm/km`, rounded up.
fn cable_loss(length_mm: u64, attenuation: u64) -> u64 {
    let product = u128::from(length_mm) * 1_000_000 * u128::from(attenuation);
    u64::try_from(product.div_ceil(1_000_000_000_000)).unwrap()
}

#[derive(Clone, Copy)]
struct Lengths {
    patch: u64,
    trunk: u64,
    drop: u64,
}

/// The lengths `design.v` states, checked against the text so the test cannot drift from it.
fn design_lengths() -> Lengths {
    let text = fs::read_to_string(example().join("design.v")).unwrap();
    for needle in [
        "LENGTH_MM(2000)) patch(",
        "LENGTH_MM(400000)) trunk(",
        "LENGTH_MM(5000)) cable(",
    ] {
        assert!(text.contains(needle), "design.v states {needle}");
    }
    Lengths {
        patch: 2000,
        trunk: 400_000,
        drop: 5000,
    }
}

struct Expected {
    loss: u64,
    length_nm: u64,
    budget: u64,
    reach_nm: u64,
}

/// Loss of one passive crossing from the panel and connector facts of the specification: the
/// pairs at the loss of the connector of each face used, plus the internal loss.
fn panel_loss(spec: &Value, name: &str, pairs: Option<u64>) -> u64 {
    let id = format!("lane-shuffle.{name}.v1");
    let part = spec["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap();
    let panel = &part["panel"];
    let face = |side: &str| -> String {
        let first = panel[side][0].as_str().unwrap();
        part["terminals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == first)
            .unwrap()["connector"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let pair = |connector: &str| -> u64 {
        spec["connectors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == connector)
            .unwrap()["mated_pair_loss"]["millidecibels"]
            .as_u64()
            .unwrap()
    };
    let pairs = pairs.unwrap_or_else(|| panel["mated_pairs"].as_u64().unwrap());
    let connectors = if pairs == 1 {
        pair(&face("front"))
    } else {
        pair(&face("front")) + pair(&face("back"))
    };
    connectors + literal(&panel["internal_loss"])
}

fn expected(spec: &Value, lengths: Lengths, shuffle_pairs: Option<u64>) -> Expected {
    let find = |name: &str| -> &Value {
        let id = format!("lane-shuffle.{name}.v1");
        spec["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap()
    };
    let lane = literal(&find("lane-cable")["cable"]["attenuation"]);
    let duplex = literal(&find("duplex")["cable"]["attenuation"]);
    let loss = cable_loss(lengths.patch, lane)
        + panel_loss(spec, "shuffle", shuffle_pairs)
        + cable_loss(lengths.trunk, lane)
        + panel_loss(spec, "cassette", None)
        + cable_loss(lengths.drop, duplex);
    let mode = |name: &str| -> Value {
        find(name)["modes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == "eth100")
            .unwrap()
            .clone()
    };
    let (leaf, spine) = (mode("leaf"), mode("spine"));
    let smaller = |key: &str| {
        literal(&leaf[key]).min(literal(&spine[key])) // `reach` is stated in millimeters
    };
    Expected {
        loss,
        length_nm: (lengths.patch + lengths.trunk + lengths.drop) * 1_000_000,
        budget: smaller("max_channel_insertion_loss"),
        reach_nm: smaller("reach") * 1_000_000,
    }
}

/// The leaf to spine class of a result.
fn leaf_spine(budgets: &OpticalBudgets) -> &OpticalClass {
    let found: Vec<_> = budgets
        .classes
        .iter()
        .filter(|c| c.from.specification == "lane-shuffle.leaf.v1")
        .collect();
    assert_eq!(found.len(), 1, "one leaf to spine path class");
    found[0]
}

fn nic_class(budgets: &OpticalBudgets) -> &OpticalClass {
    let found: Vec<_> = budgets
        .classes
        .iter()
        .filter(|c| c.from.specification == "lane-shuffle.computer.v1")
        .collect();
    assert_eq!(found.len(), 1, "one computer to leaf path class");
    found[0]
}

fn terms(class: &OpticalClass) -> BTreeSet<(String, String, Option<String>)> {
    class
        .unstated
        .iter()
        .map(|u| (u.component.clone(), u.term.clone(), u.connector.clone()))
        .collect()
}

// ---- The proof design ----

#[test]
fn the_proof_design_is_one_class_within_budget_equal_to_the_closed_formula() {
    let compiled = compile_example();
    let budgets = &compiled.optical_budgets;
    assert_eq!(budgets.constraints, ConstraintMode::Strict);
    let class = leaf_spine(budgets);
    let want = expected(&spec_value(), design_lengths(), None);
    assert_eq!(class.links, 32, "4 leaves x 2 uplinks x 4 lanes");
    assert_eq!(class.state, LinkState::WithinBudget);
    assert_eq!(class.loss_mdb, want.loss);
    assert_eq!(class.length_nm, want.length_nm);
    assert_eq!(class.budget_mdb, Some(want.budget));
    assert_eq!(class.reach_nm, Some(want.reach_nm));
    assert_eq!(
        class.margin_mdb,
        Some(want.budget as i64 - want.loss as i64)
    );
    assert_eq!(
        class.reach_margin_nm,
        Some(want.reach_nm as i64 - want.length_nm as i64)
    );
    assert!(class.unstated.is_empty());
    // The contributions are every cable and every pair and are exactly the loss.
    assert_eq!(
        class.contributions.iter().map(|c| c.loss_mdb).sum::<u64>(),
        class.loss_mdb
    );
    // Five parts in the order of the lane: patch, shuffle, trunk, cassette, single-lane cable.
    let path: Vec<_> = class
        .path
        .iter()
        .map(|s| s.specification.as_str())
        .collect();
    assert_eq!(
        path,
        [
            "lane-shuffle.lane-cable.v1",
            "lane-shuffle.shuffle.v1",
            "lane-shuffle.lane-cable.v1",
            "lane-shuffle.cassette.v1",
            "lane-shuffle.duplex.v1",
        ]
    );
    // The cassette's front is the Mpo12 face and its back the LcDuplex face, whichever way the
    // link was walked.
    assert_eq!(class.path[3].front_connector.as_deref(), Some("Mpo12"));
    assert_eq!(class.path[3].back_connector.as_deref(), Some("LcDuplex"));
    // Rounded up: the 2 m patch at the stated attenuation is a fraction of a millidecibel and
    // still costs one.
    let patch = &class.contributions[0];
    assert_eq!(patch.component, "lane-shuffle.lane-cable.v1");
    assert!(patch.loss_mdb >= 1);
    assert!(class.worst_link.contains(" -> "));
}

#[test]
fn links_without_facts_are_unknown_never_passing() {
    let compiled = compile_example();
    let class = nic_class(&compiled.optical_budgets);
    // The computer to leaf links state no loss facts: eight links, unknown, listing every term.
    assert_eq!(class.links, 8);
    assert_eq!(class.state, LinkState::Unknown);
    assert_eq!(class.margin_mdb, None);
    assert_eq!(class.reach_margin_nm, None);
    let unstated = terms(class);
    for want in [
        ("lane-shuffle.fiber.v1", "attenuation"),
        (
            "lane-shuffle.computer.v1 mode eth400",
            "max_channel_insertion_loss",
        ),
        ("lane-shuffle.computer.v1 mode eth400", "reach"),
        (
            "lane-shuffle.leaf.v1 mode eth400",
            "max_channel_insertion_loss",
        ),
        ("lane-shuffle.leaf.v1 mode eth400", "reach"),
    ] {
        assert!(
            unstated.contains(&(want.0.into(), want.1.into(), None)),
            "{want:?} in {unstated:?}"
        );
    }
    // Its own length is a known term and is counted.
    assert_eq!(class.length_nm, 3_000_000_000);
}

#[test]
fn removing_one_fact_turns_exactly_the_links_through_that_part_unknown() {
    type Remove = fn(&mut Value);
    let cases: Vec<(&str, Remove, Vec<(&str, &str, Option<&str>)>)> = vec![
        (
            "the shuffle part's internal loss",
            |s| {
                component(s, "shuffle")["panel"]
                    .as_object_mut()
                    .unwrap()
                    .remove("internal_loss");
            },
            vec![("lane-shuffle.shuffle.v1", "internal_loss", None)],
        ),
        (
            "the cassette's mated pairs",
            |s| {
                component(s, "cassette")["panel"]
                    .as_object_mut()
                    .unwrap()
                    .remove("mated_pairs");
            },
            vec![("lane-shuffle.cassette.v1", "mated_pairs", None)],
        ),
        (
            "the single-lane cable's attenuation",
            |s| {
                component(s, "duplex")["cable"]
                    .as_object_mut()
                    .unwrap()
                    .remove("attenuation");
            },
            vec![("lane-shuffle.duplex.v1", "attenuation", None)],
        ),
        (
            "the patch and trunk attenuation",
            |s| {
                component(s, "lane-cable")["cable"]
                    .as_object_mut()
                    .unwrap()
                    .remove("attenuation");
            },
            vec![("lane-shuffle.lane-cable.v1", "attenuation", None)],
        ),
        (
            "the LcDuplex pair loss",
            |s| {
                connector_mut(s, "LcDuplex")
                    .as_object_mut()
                    .unwrap()
                    .remove("mated_pair_loss");
            },
            vec![(
                "lane-shuffle.cassette.v1",
                "mated_pair_loss",
                Some("LcDuplex"),
            )],
        ),
        (
            "the spine's reach",
            |s| {
                mode_of(s, "spine", "eth100")
                    .as_object_mut()
                    .unwrap()
                    .remove("reach");
            },
            vec![("lane-shuffle.spine.v1 mode eth100", "reach", None)],
        ),
        (
            "the leaf's channel insertion loss",
            |s| {
                mode_of(s, "leaf", "eth100")["max_channel_insertion_loss"] =
                    json!({"value": {"unknown": "not stated"}, "unit": "millidecibels"});
            },
            vec![(
                "lane-shuffle.leaf.v1 mode eth100",
                "max_channel_insertion_loss",
                None,
            )],
        ),
    ];
    let base = compile_example();
    let base_nic = nic_class(&base.optical_budgets).clone();
    for (what, remove, want) in cases {
        let temp = with_spec(remove);
        let compiled = compile_in(&temp, ConstraintMode::Strict).unwrap();
        let class = leaf_spine(&compiled.optical_budgets);
        assert_eq!(class.state, LinkState::Unknown, "{what}");
        assert_eq!(class.links, 32, "{what}: every lane link crosses the part");
        assert_eq!(class.margin_mdb, None, "{what}");
        let got = terms(class);
        for (component, term, connector) in &want {
            assert!(
                got.contains(&(
                    (*component).into(),
                    (*term).into(),
                    connector.map(str::to_owned)
                )),
                "{what}: {component} {term} in {got:?}"
            );
        }
        // Nothing else is named unstated: the other terms are all stated.
        let named: BTreeSet<_> = want
            .iter()
            .map(|w| (w.0.to_owned(), w.1.to_owned()))
            .collect();
        assert!(
            got.iter()
                .all(|g| named.contains(&(g.0.clone(), g.1.clone()))),
            "{what}: only the removed fact is unstated, got {got:?}"
        );
        // The links that do not cross the part are untouched.
        assert_eq!(nic_class(&compiled.optical_budgets), &base_nic, "{what}");
    }
    // A part no leaf to spine lane crosses (the computer to leaf cable) changes nothing there.
    let temp = with_spec(|s| {
        component(s, "fiber")["cable"]["attenuation"] = json!({
            "value": {"literal": 400}, "unit": "millidecibels_per_kilometer"
        });
    });
    let compiled = compile_in(&temp, ConstraintMode::Strict).unwrap();
    assert_eq!(
        leaf_spine(&compiled.optical_budgets),
        leaf_spine(&base.optical_budgets)
    );
}

// ---- Over budget ----

fn trunk_of(mm: u64) -> impl Fn(String) -> String {
    move |design| {
        design.replace(
            "LENGTH_MM(400000)) trunk(",
            &format!("LENGTH_MM({mm})) trunk("),
        )
    }
}

#[test]
fn a_trunk_past_the_reach_is_over_budget_with_the_exact_shortfall() {
    let lengths = Lengths {
        trunk: 500_000,
        ..design_lengths()
    };
    let spec = spec_value();
    let want = expected(&spec, lengths, None);
    let temp = with_design(trunk_of(lengths.trunk));
    let compiled = compile_in(&temp, ConstraintMode::Warn).unwrap();
    let class = leaf_spine(&compiled.optical_budgets);
    assert_eq!(class.state, LinkState::OverBudget);
    assert_eq!(class.length_nm, want.length_nm);
    assert_eq!(class.loss_mdb, want.loss);
    let shortfall = want.length_nm as i64 - want.reach_nm as i64;
    assert!(shortfall > 0);
    assert_eq!(class.reach_margin_nm, Some(-shortfall));
    // Loss is still within the budget: only the reach is exceeded.
    assert_eq!(
        class.margin_mdb,
        Some(want.budget as i64 - want.loss as i64)
    );
    assert!(class.margin_mdb.unwrap() > 0);
    // The finding names the link, each component with its contribution and the shortfall.
    let message = class.over_budget_message();
    assert!(message.contains("exceeds the reach"), "{message}");
    assert!(
        message.contains(&format!(
            "by {}.{:03} m",
            shortfall / 1_000_000_000,
            (shortfall / 1_000_000) % 1000
        )),
        "{message}"
    );
    assert!(
        message.contains("lane-shuffle.shuffle.v1 front_mated_pair (Mpo12)"),
        "{message}"
    );
    assert!(message.contains(&class.worst_link), "{message}");
    // Strict, the default, fails the build with that finding.
    let error = format!(
        "{:#}",
        compile_in(&temp, ConstraintMode::Strict).unwrap_err()
    );
    assert!(error.contains("is over budget"), "{error}");
    assert!(error.contains("exceeds the reach"), "{error}");
}

#[test]
fn a_loss_past_the_budget_is_over_budget_with_the_exact_shortfall() {
    // Both ends accept one millidecibel less than the lane loses.
    let spec = spec_value();
    let want = expected(&spec, design_lengths(), None);
    let tight = want.loss - 1;
    let temp = with_spec(|s| {
        for name in ["leaf", "spine"] {
            mode_of(s, name, "eth100")["max_channel_insertion_loss"]["value"]["literal"] =
                json!(tight);
        }
    });
    let compiled = compile_in(&temp, ConstraintMode::Warn).unwrap();
    let class = leaf_spine(&compiled.optical_budgets);
    assert_eq!(class.state, LinkState::OverBudget);
    assert_eq!(class.loss_mdb, want.loss);
    assert_eq!(class.budget_mdb, Some(tight));
    assert_eq!(class.margin_mdb, Some(-1));
    // The reach is fine and its margin is the closed formula's.
    assert_eq!(
        class.reach_margin_nm,
        Some(want.reach_nm as i64 - want.length_nm as i64)
    );
    let message = class.over_budget_message();
    assert!(message.contains("exceeds the budget"), "{message}");
    assert!(message.contains("by 0.001 dB"), "{message}");
    let error = format!(
        "{:#}",
        compile_in(&temp, ConstraintMode::Strict).unwrap_err()
    );
    assert!(error.contains("by 0.001 dB"), "{error}");
    // A budget equal to the loss is within budget with a zero margin: the limit is inclusive.
    let exact = with_spec(|s| {
        for name in ["leaf", "spine"] {
            mode_of(s, name, "eth100")["max_channel_insertion_loss"]["value"]["literal"] =
                json!(want.loss);
        }
    });
    let compiled = compile_in(&exact, ConstraintMode::Strict).unwrap();
    let class = leaf_spine(&compiled.optical_budgets);
    assert_eq!(class.state, LinkState::WithinBudget);
    assert_eq!(class.margin_mdb, Some(0));
}

#[test]
fn a_trunk_past_both_limits_reports_both_shortfalls() {
    let lengths = Lengths {
        trunk: 6_000_000,
        ..design_lengths()
    };
    let want = expected(&spec_value(), lengths, None);
    let temp = with_design(trunk_of(lengths.trunk));
    let compiled = compile_in(&temp, ConstraintMode::Warn).unwrap();
    let class = leaf_spine(&compiled.optical_budgets);
    assert_eq!(class.state, LinkState::OverBudget);
    assert_eq!(class.loss_mdb, want.loss);
    assert!(want.loss > want.budget);
    assert_eq!(
        class.margin_mdb,
        Some(want.budget as i64 - want.loss as i64)
    );
    assert_eq!(
        class.reach_margin_nm,
        Some(want.reach_nm as i64 - want.length_nm as i64)
    );
    let message = class.over_budget_message();
    assert!(message.contains("exceeds the budget") && message.contains("exceeds the reach"));
}

#[test]
fn over_budget_is_decided_with_unknown_terms_present() {
    // The cassette's internal loss is unstated and the trunk is past the reach: the stated terms
    // alone decide it, so the class is over budget, not unknown, and still lists the gap.
    let temp = mutated(
        trunk_of(500_000),
        |c| c,
        |s| {
            component(s, "cassette")["panel"]
                .as_object_mut()
                .unwrap()
                .remove("internal_loss");
        },
        |_| {},
    );
    let compiled = compile_in(&temp, ConstraintMode::Warn).unwrap();
    let class = leaf_spine(&compiled.optical_budgets);
    assert_eq!(class.state, LinkState::OverBudget);
    assert!(terms(class).contains(&(
        "lane-shuffle.cassette.v1".into(),
        "internal_loss".into(),
        None
    )));
    // And the same unknown term alone, within the reach, stays unknown.
    let temp = with_spec(|s| {
        component(s, "cassette")["panel"]
            .as_object_mut()
            .unwrap()
            .remove("internal_loss");
    });
    let class_state = leaf_spine(
        &compile_in(&temp, ConstraintMode::Strict)
            .unwrap()
            .optical_budgets,
    )
    .state;
    assert_eq!(class_state, LinkState::Unknown);
}

#[test]
fn the_smaller_budget_and_reach_of_two_different_ends_decide() {
    let spec = spec_value();
    let want = expected(&spec, design_lengths(), None);
    let temp = with_spec(|s| {
        mode_of(s, "leaf", "eth100")["max_channel_insertion_loss"]["value"]["literal"] =
            json!(want.loss + 500);
        mode_of(s, "spine", "eth100")["max_channel_insertion_loss"]["value"]["literal"] =
            json!(want.loss + 100);
        let reach_mm = want.length_nm / 1_000_000;
        mode_of(s, "leaf", "eth100")["reach"]["value"]["literal"] = json!(reach_mm + 9_000);
        mode_of(s, "spine", "eth100")["reach"]["value"]["literal"] = json!(reach_mm + 4_000);
    });
    let compiled = compile_in(&temp, ConstraintMode::Strict).unwrap();
    let class = leaf_spine(&compiled.optical_budgets);
    assert_eq!(
        class.budget_mdb,
        Some(want.loss + 100),
        "the spine's is smaller"
    );
    assert_eq!(class.margin_mdb, Some(100));
    assert_eq!(class.reach_nm, Some(want.length_nm + 4_000 * 1_000_000));
    assert_eq!(class.reach_margin_nm, Some(4_000 * 1_000_000));
}

#[test]
fn a_part_with_one_mated_pair_loses_less_than_one_with_two() {
    let spec = spec_value();
    let two = expected(&spec, design_lengths(), None);
    let one = expected(&spec, design_lengths(), Some(1));
    // The shuffle's faces are both Mpo12: one pair instead of two removes exactly one pair loss.
    let pair = spec["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "Mpo12")
        .unwrap()["mated_pair_loss"]["millidecibels"]
        .as_u64()
        .unwrap();
    assert_eq!(two.loss - one.loss, pair);
    let temp = with_spec(|s| {
        // An adapter holds no fiber inside and has no map; its one adapter is left unstated, so the
        // loss is the only thing this case changes (RT-ARCH-817).
        let panel = component(s, "shuffle")["panel"].as_object_mut().unwrap();
        panel.insert("mated_pairs".into(), json!(1));
        panel.insert("fiber".into(), json!("none"));
        panel.remove("face_adapter");
        panel.remove("fiber_map");
    });
    let compiled = compile_in(&temp, ConstraintMode::Strict).unwrap();
    let class = leaf_spine(&compiled.optical_budgets);
    assert_eq!(class.loss_mdb, one.loss);
    assert!(class
        .contributions
        .iter()
        .any(|c| c.component == "lane-shuffle.shuffle.v1" && c.term == "mated_pair"));
    // An adapter whose two faces are different connectors cannot say which grade its one pair
    // is: that term is unstated, not guessed. The cassette's faces are Mpo12 and LcDuplex.
    let temp = with_spec(|s| {
        let panel = component(s, "cassette")["panel"].as_object_mut().unwrap();
        panel.insert("mated_pairs".into(), json!(1));
        panel.insert("fiber".into(), json!("none"));
        panel.remove("face_adapter");
        panel.remove("fiber_map");
    });
    let compiled = compile_in(&temp, ConstraintMode::Strict).unwrap();
    let class = leaf_spine(&compiled.optical_budgets);
    assert_eq!(class.state, LinkState::Unknown);
    assert!(
        class
            .unstated
            .iter()
            .any(|u| u.term == "mated_pair_loss"
                && u.connector.as_deref() == Some("Mpo12 / LcDuplex"))
    );
}

// ---- strict and warn ----

#[test]
fn warn_builds_persists_the_warning_and_never_reports_the_link_as_passing() {
    use fabric_engine::{model_store::physical, term_graph::producer_fact};

    let temp = with_design(trunk_of(500_000));
    // Strict, the default, fails.
    assert!(compile_in(&temp, ConstraintMode::Strict).is_err());
    // Warn builds.
    let compiled = compile_in(&temp, ConstraintMode::Warn).unwrap();
    let persisted = producer_fact(&compiled.stored, "optical_budgets")
        .unwrap()
        .expect("optical_budgets fact");
    assert_eq!(persisted["constraints"], "warn");
    let rows: Vec<&Value> = persisted["classes"].as_array().unwrap().iter().collect();
    let over: Vec<_> = rows
        .iter()
        .filter(|c| c["state"] == "over_budget")
        .collect();
    assert_eq!(over.len(), 1, "the over-budget class is recorded");
    assert!(
        rows.iter().all(|c| c["state"] != "within_budget"
            || c["from"]["specification"] != "lane-shuffle.leaf.v1"),
        "no row reports the over-budget link as passing"
    );
    // A model built under warn reopens under warn.
    let (_, db) = physical::open_archive(compiled.archive.path()).unwrap();
    let reopened = physical::load_primary(&db).unwrap();
    assert_eq!(
        reopened.optical_budgets().unwrap(),
        compiled.optical_budgets
    );
}

#[test]
fn warn_does_not_relax_a_constraint_that_decides_the_model() {
    // The hop bound is a hard constraint on the model: it fails under warn exactly as under strict.
    let tight = mutated(
        |d| d,
        |c| c.replace("RT_MAX_HOP_COUNT 10", "RT_MAX_HOP_COUNT 9"),
        |_| {},
        |_| {},
    );
    for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
        let error = format!("{:#}", compile_in(&tight, mode).unwrap_err());
        assert!(
            error.contains("is 10 graph-edge hops, exceeding 9"),
            "{mode:?}: {error}"
        );
    }
}

#[test]
fn the_resolver_searches_past_an_over_budget_candidate_only_under_strict() {
    // TRUNK_MM is a searched parameter: 500 m is over the reach, 400 m is within it.
    let temp = mutated(
        |d| {
            d.replace("module design;\n    ls_plane plane();", "module design #(parameter TRUNK_MM=400000);\n    ls_plane #(.TRUNK_MM(TRUNK_MM)) plane();")
                .replace("module ls_plane;", "module ls_plane #(parameter TRUNK_MM=400000);")
                // The trunks are in the shuffle tray: the length reaches them as its parameter.
                .replace(
                    "module ls_shuffle_tray #(parameter POPULATED=2)",
                    "module ls_shuffle_tray #(parameter POPULATED=2,TRUNK_MM=400000)",
                )
                .replace(
                    "ls_shuffle_tray #(.POPULATED(UPLINKS)) eor(",
                    "ls_shuffle_tray #(.POPULATED(UPLINKS),.TRUNK_MM(TRUNK_MM)) eor(",
                )
                .replace("LENGTH_MM(400000)) trunk(", "LENGTH_MM(TRUNK_MM)) trunk(")
        },
        |c| c,
        |_| {},
        |m| {
            m["parameter_domains"] = json!({"TRUNK_MM": [500000, 400000]});
        },
    );
    let strict = compile_in(&temp, ConstraintMode::Strict).unwrap();
    let outcomes = &strict.resolution.candidates;
    assert_eq!(outcomes.len(), 2);
    let over = outcomes
        .iter()
        .find(|o| {
            o.parameters["TRUNK_MM"] == fabric_verilog::project::ParameterValue::Integer(500000)
        })
        .unwrap();
    assert!(
        !over.feasible,
        "an over-budget candidate is infeasible under strict"
    );
    assert!(over.rejection.as_deref().unwrap().contains("over budget"));
    assert_eq!(
        leaf_spine(&strict.optical_budgets).state,
        LinkState::WithinBudget,
        "the selected candidate is the one that closes"
    );
    // When no candidate closes, the build fails as infeasible and names the over-budget link.
    let only_over = mutated(
        |d| {
            d.replace("module design;\n    ls_plane plane();", "module design #(parameter TRUNK_MM=400000);\n    ls_plane #(.TRUNK_MM(TRUNK_MM)) plane();")
                .replace("module ls_plane;", "module ls_plane #(parameter TRUNK_MM=400000);")
                // The trunks are in the shuffle tray: the length reaches them as its parameter.
                .replace(
                    "module ls_shuffle_tray #(parameter POPULATED=2)",
                    "module ls_shuffle_tray #(parameter POPULATED=2,TRUNK_MM=400000)",
                )
                .replace(
                    "ls_shuffle_tray #(.POPULATED(UPLINKS)) eor(",
                    "ls_shuffle_tray #(.POPULATED(UPLINKS),.TRUNK_MM(TRUNK_MM)) eor(",
                )
                .replace("LENGTH_MM(400000)) trunk(", "LENGTH_MM(TRUNK_MM)) trunk(")
        },
        |c| c,
        |_| {},
        |m| {
            m["parameter_domains"] = json!({"TRUNK_MM": [500000, 600000]});
        },
    );
    let error = format!(
        "{:#}",
        compile_in(&only_over, ConstraintMode::Strict).unwrap_err()
    );
    assert!(error.contains("infeasible: all 2"), "{error}");
    assert!(error.contains("is over budget"), "{error}");
    assert!(compile_in(&only_over, ConstraintMode::Warn).is_ok());
    let warn = compile_in(&temp, ConstraintMode::Warn).unwrap();
    assert!(
        warn.resolution.candidates.iter().all(|o| o.feasible),
        "under warn both candidates are feasible"
    );
    assert!(warn
        .optical_budgets
        .classes
        .iter()
        .any(|c| c.state == LinkState::OverBudget || c.state == LinkState::WithinBudget));
}

// ---- Reload ----

#[test]
fn a_persisted_result_is_revalidated_and_a_tampered_one_is_refused() {
    use fabric_engine::model_store::{self, physical};

    let compiled = compile_example();
    let (_, db) = physical::open_archive(compiled.archive.path()).unwrap();
    let restored = physical::load_primary(&db).unwrap();
    assert_eq!(
        restored.optical_budgets().unwrap(),
        compiled.optical_budgets
    );

    let replay_dir = tempfile::tempdir().unwrap();
    assert_eq!(
        physical::rebuild_matching(
            &example().join("design.v"),
            replay_dir.path(),
            ConstraintMode::Strict,
            &compiled.seal,
        )
        .unwrap(),
        compiled.seal
    );

    let sqlite_path = compiled.archive.path().join(model_store::MODEL_FILE);
    let mut bytes = fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&sqlite_path, &bytes).unwrap();
    let tamper_err = format!(
        "{:#}",
        physical::open_sealed(&sqlite_path, &compiled.seal).unwrap_err()
    );
    assert!(tamper_err.contains("integrity mismatch"), "{tamper_err}");

    // A model built under `warn` with an over-budget link replays under `warn` and is refused under `strict`.
    let temp = with_design(trunk_of(500_000));
    let warned = compile_in(&temp, ConstraintMode::Warn).unwrap();
    let warn_replay = tempfile::tempdir().unwrap();
    assert_eq!(
        physical::rebuild_matching(
            &temp.path().join("design.v"),
            warn_replay.path(),
            ConstraintMode::Warn,
            &warned.seal,
        )
        .unwrap(),
        warned.seal
    );
    let strict_replay = tempfile::tempdir().unwrap();
    let error = format!(
        "{:#}",
        physical::rebuild_matching(
            &temp.path().join("design.v"),
            strict_replay.path(),
            ConstraintMode::Strict,
            &warned.seal,
        )
        .unwrap_err()
    );
    assert!(error.contains("over budget"), "{error}");
}

// ---- Designs without loss facts ----

#[test]
fn an_existing_optical_design_without_facts_reports_its_links_unknown() {
    // Not one of the designs given facts: its fiber links are all assessed, none passes.
    let design = root().join("examples/designs/lane-diversity-800g-8xlc/design.v");
    let compiled = compile_path(&design, ConstraintMode::Strict).unwrap();
    let classes = &compiled.optical_budgets.classes;
    assert!(!classes.is_empty());
    assert!(classes.iter().all(|c| c.state == LinkState::Unknown));
    assert!(classes
        .iter()
        .all(|c| !c.unstated.is_empty() && c.contributions.is_empty()));
    assert!(classes.iter().map(|c| c.links).sum::<u64>() > 0);
}

#[test]
fn a_lane_diversity_design_counts_one_mated_pair_per_adapter() {
    let design = root().join("examples/designs/lane-diversity-800g-2xmpo8/design.v");
    let compiled = compile_path(&design, ConstraintMode::Strict).unwrap();
    let classes = &compiled.optical_budgets.classes;
    assert!(
        classes.iter().all(|c| c.state == LinkState::WithinBudget),
        "{classes:#?}"
    );
    let spec: Value = serde_json::from_str(
        &fs::read_to_string(
            root().join("specifications/configured/lane-diversity-800g-2xmpo8.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let pair = |id: &str| -> u64 {
        spec["connectors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap()["mated_pair_loss"]["millidecibels"]
            .as_u64()
            .unwrap()
    };
    // The leaf panel is an LcDuplex adapter: its crossing is one pair at the LcDuplex loss, with
    // the internal loss it states; the compute panel is a cassette of two pairs.
    let class = classes
        .iter()
        .find(|c| {
            c.path
                .iter()
                .any(|s| s.specification.ends_with("leaf_panel.v1"))
        })
        .unwrap();
    let adapter: Vec<_> = class
        .contributions
        .iter()
        .filter(|c| c.component.ends_with("leaf_panel.v1"))
        .collect();
    assert_eq!(
        adapter
            .iter()
            .map(|c| (c.term.as_str(), c.loss_mdb))
            .collect::<Vec<_>>(),
        [("mated_pair", pair("LcDuplex")), ("internal_loss", 0)]
    );
    let cassette: Vec<_> = class
        .contributions
        .iter()
        .filter(|c| c.component.ends_with("compute_panel.v1"))
        .map(|c| (c.term.as_str(), c.connector.as_deref(), c.loss_mdb))
        .collect();
    assert_eq!(
        cassette,
        [
            ("front_mated_pair", Some("Mpo8"), pair("Mpo8")),
            ("back_mated_pair", Some("LcDuplex"), pair("LcDuplex")),
            ("internal_loss", None, 0),
        ]
    );
}

// ---- Every loss value in the repository cites a source or is configured intent ----

fn json_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(
            name.as_ref(),
            "target" | ".git" | "node_modules" | ".claude" | ".trail"
        ) {
            continue;
        }
        if entry.file_type().unwrap().is_dir() {
            json_files(&path, out);
        } else if name.ends_with(".json") {
            out.push(path);
        }
    }
}

/// Every specification file in the repository that states a loss value, and that value's source.
#[test]
fn every_loss_value_in_the_repository_cites_a_source_or_is_configured_intent() {
    let mut files = Vec::new();
    json_files(&root(), &mut files);
    let keys = [
        "\"attenuation\"",
        "\"mated_pairs\"",
        "\"internal_loss\"",
        "\"max_channel_insertion_loss\"",
        "\"mated_pair_loss\"",
        "\"reach\"",
        // RT-ARCH-817: fiber type, grade and polarity facts, and a reach per grade, follow it too.
        "\"by_grade\"",
        "\"fiber_type\"",
        "\"face_adapter\"",
        "\"fiber_map\"",
        "\"polarity\"",
        // RT-ARCH-818: latency values follow the same rule.
        "\"propagation_delay\"",
        "\"forwarding_latency\"",
        "\"optic_latency\"",
        "\"internal_latency\"",
    ];
    let mut stated = 0;
    for path in files {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if !text.contains("computwin.specifications.v1") || !keys.iter().any(|k| text.contains(k)) {
            continue;
        }
        let value: Value = serde_json::from_str(&text).unwrap();
        let shown = path.strip_prefix(root()).unwrap().display().to_string();
        for entry in value["connectors"].as_array().into_iter().flatten() {
            if let Some(loss) = entry.get("mated_pair_loss") {
                stated += 1;
                let source = &loss["source"];
                fabric_model::optical::check_loss_source(
                    source["title"].as_str().unwrap_or_default(),
                    source["reference"].as_str().unwrap_or_default(),
                    source["revision"].as_str().unwrap_or_default(),
                )
                .unwrap_or_else(|e| panic!("{shown}: connector {}: {e}", entry["id"]));
            }
        }
        for component in value["components"].as_array().into_iter().flatten() {
            let states = component["cable"].get("attenuation").is_some()
                || component["cable"].get("fiber").is_some()
                || component["cable"].get("polarity").is_some()
                || component["panel"].get("fiber").is_some()
                || component["panel"].get("face_adapter").is_some()
                || component["panel"].get("fiber_map").is_some()
                || component["panel"].get("mated_pairs").is_some()
                || component["panel"].get("internal_loss").is_some()
                || component["cable"].get("propagation_delay").is_some()
                || component["panel"].get("internal_latency").is_some()
                || component["modes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|m| {
                        m.get("max_channel_insertion_loss").is_some()
                            || m.get("reach").is_some()
                            || m.get("fiber_type").is_some()
                            || m.get("forwarding_latency").is_some()
                            || m.get("optic_latency").is_some()
                    });
            if !states {
                continue;
            }
            stated += 1;
            let source = &component["source"];
            fabric_model::optical::check_loss_source(
                source["title"].as_str().unwrap_or_default(),
                source["reference"].as_str().unwrap_or_default(),
                source["revision"].as_str().unwrap_or_default(),
            )
            .unwrap_or_else(|e| panic!("{shown}: component {}: {e}", component["id"]));
        }
    }
    assert!(stated > 0, "the repository states loss values");
}

#[test]
fn a_loss_value_without_a_cited_or_configured_source_is_refused_when_the_specification_reads() {
    // The component's source neither cites a URL and a date nor says it is configured.
    let temp = with_spec(|s| {
        component(s, "duplex")["source"] = json!({
            "title": "Vendor datasheet", "reference": "a binder", "revision": "3"
        });
    });
    let error = format!(
        "{:#}",
        compile_in(&temp, ConstraintMode::Strict).unwrap_err()
    );
    assert!(error.contains("must cite its source"), "{error}");
}
