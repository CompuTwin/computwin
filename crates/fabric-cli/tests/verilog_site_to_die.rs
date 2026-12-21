//! Acceptance cases A1-A14 of the site-to-die reference design (RT-ARCH-799).
//!
//! `examples/designs/site-to-die/cases.json` lists one case per acceptance row, each a variant of the
//! reference design with exactly one fault. A `pending` case asserts the exact outcome the tool gives
//! today and fails when it changes, so the developer promotes it to `pass` with its fixed target
//! outcome (the ratchet). A `pass` case asserts the target outcome.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const IDS: [&str; 19] = [
    "A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8", "A9", "A10", "A11", "A12", "A13", "A14", "A15",
    "A16", "A17", "A18", "A19",
];
const PAIRS: [(&str, &str); 4] = [("A2", "A3"), ("A4", "A5"), ("A7", "A8"), ("A15", "A16")];

fn example() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/site-to-die")
}

fn manifest() -> Value {
    serde_json::from_slice(&fs::read(example().join("cases.json")).expect("read cases.json"))
        .expect("cases.json is JSON")
}

/// The manifest a case runs: its own `design` (a smaller design that isolates the construct) or
/// the reference design.
fn design_of(case: &Value) -> String {
    match case["design"].as_str() {
        Some(design) => design.to_string(),
        None => text(&manifest(), "design").to_string(),
    }
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} must be a string in {value}"))
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} must be an array in {value}"))
        .iter()
        .map(|s| s.as_str().expect("string").to_string())
        .collect()
}

/// Whether `status` is `pass` or `pending RT-ARCH-NNN` with an optional ` work N`.
fn well_formed_status(status: &str) -> bool {
    if status == "pass" {
        return true;
    }
    let Some(rest) = status.strip_prefix("pending RT-ARCH-") else {
        return false;
    };
    let (number, work) = match rest.split_once(" work ") {
        Some((number, work)) => (number, Some(work)),
        None => (rest, None),
    };
    !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
        && work.map_or(true, |w| {
            w.len() == 1 && w.bytes().all(|b| b.is_ascii_digit())
        })
}

fn well_formed_expect(expect: &Value, steps: usize) -> Result<(), String> {
    let step = expect["step"].as_u64().ok_or("step must be a number")? as usize;
    if step >= steps {
        return Err(format!("step {step} is not one of the {steps} commands"));
    }
    let exit = expect["exit"].as_i64().ok_or("exit must be a number")?;
    if !(0..=1).contains(&exit) {
        return Err(format!("exit {exit} must be 0 or 1"));
    }
    let contains = expect["contains"]
        .as_array()
        .ok_or("contains must be an array")?;
    if contains.is_empty()
        || contains
            .iter()
            .any(|s| s.as_str().map_or(true, str::is_empty))
    {
        return Err("contains must be a nonempty list of nonempty strings".into());
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        let target = to.join(&name);
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else if name != "cases.json" && name != "README.md" {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The reference design with the case's one fault applied, in `dir`. Returns the manifest path.
fn materialize(case: &Value, dir: &Path) -> PathBuf {
    copy_tree(&example(), dir);
    let variant = &case["variant"];
    for edit in variant["edits"].as_array().expect("edits") {
        let path = dir.join(text(edit, "file"));
        let source = fs::read_to_string(&path).unwrap();
        let find = text(edit, "find");
        assert_eq!(
            source.matches(find).count(),
            1,
            "{}: the edit anchor must occur exactly once in {}: {find:?}",
            text(case, "id"),
            text(edit, "file")
        );
        fs::write(&path, source.replacen(find, text(edit, "replace"), 1)).unwrap();
    }
    let manifest_path = dir.join(design_of(case));
    if let Some(fields) = variant["drop_manifest_fields"].as_array() {
        // Manifest fields the reader does not know yet would be rejected before anything else
        // runs; dropping them lets the case reach its own first unsupported construct.
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        for field in fields {
            let field = field.as_str().expect("field name");
            manifest
                .as_object_mut()
                .unwrap()
                .remove(field)
                .unwrap_or_else(|| panic!("the manifest has no field {field}"));
        }
        fs::write(
            &manifest_path,
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
    }
    if let Some(first) = variant["first_spec"].as_str() {
        // Which unsupported construct is reported first depends on the order the specification
        // files are read; this only reorders them.
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        let files = manifest["specifications"].as_array_mut().unwrap();
        let at = files
            .iter()
            .position(|f| f == first)
            .unwrap_or_else(|| panic!("first_spec {first} is not a specification of the design"));
        let file = files.remove(at);
        files.insert(0, file);
        fs::write(
            &manifest_path,
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
    }
    manifest_path
}

struct Run {
    exit: i32,
    output: String,
}

/// Run commands in order, stopping after the first failing one. Returns each run so far.
fn run_commands(case: &Value, design: &Path, dir: &Path) -> Vec<Run> {
    let graph = dir.join("site-to-die.graph");
    let mut runs = Vec::new();
    for command in case["commands"].as_array().expect("commands") {
        let args: Vec<String> = command
            .as_array()
            .expect("command is an argument list")
            .iter()
            .map(|a| {
                a.as_str()
                    .unwrap()
                    .replace("{design}", design.to_str().unwrap())
                    .replace("{graph}", graph.to_str().unwrap())
                    .replace("{dir}", dir.to_str().unwrap())
            })
            .collect();
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(&args)
            .output()
            .unwrap();
        let exit = output.status.code().expect("the CLI exited by signal");
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        // Paths of the scratch copy are not part of an outcome.
        let text = text.replace(dir.to_str().unwrap(), "<dir>");
        runs.push(Run { exit, output: text });
        if exit != 0 {
            break;
        }
    }
    runs
}

/// The failed `validate` rows of an output: each row's rule identifier and its message, in the
/// order the report prints them. The `Result:` line is not a row.
fn failed_rows(output: &str) -> Vec<(String, String)> {
    output
        .lines()
        .filter_map(|line| {
            let row = line.trim_start().strip_prefix('\u{2717}')?;
            let (rule, rest) = row.trim_start().split_once(char::is_whitespace)?;
            let (_, message) = rest.split_once("FAIL")?;
            let message = message.trim().strip_prefix('(')?.strip_suffix(')')?;
            Some((rule.to_string(), message.to_string()))
        })
        .collect()
}

/// The rule identifiers a run failed with: the distinct rules of its failed rows, sorted. The
/// identifier is the rule, so a pair is asserted on it and never on the wording.
fn failed_rules(output: &str) -> Vec<String> {
    let mut rules: Vec<String> = failed_rows(output)
        .into_iter()
        .map(|(rule, _)| rule)
        .collect();
    rules.sort();
    rules.dedup();
    rules
}

/// The message of a failed row with its names taken out: every path, every number or range and
/// every connector name (the word after `connector`). It is the secondary comparison of a pair,
/// after the rule identifier, and it excuses nothing else: an optional note of a message is cut
/// only where a test says so with [`without_note`], so two different failures cannot look alike
/// because the template swallowed what tells them apart. A rejection that is no named row has no
/// rule, so it has no template here either.
fn template(message: &str) -> String {
    let mut after_connector = false;
    let mut after_end = false;
    let mut after_conductor = false;
    message
        .split_whitespace()
        .map(|word| {
            let word = word.trim_end_matches([':', ',']);
            let name = std::mem::replace(&mut after_connector, word == "connector");
            let end_name = std::mem::replace(&mut after_end, word == "end");
            let conductor_name = std::mem::replace(&mut after_conductor, word == "conductor");
            if end_name {
                "<end>"
            } else if conductor_name {
                "<conductor>"
            } else if name {
                "<connector>"
            } else if word.contains('/') {
                "<path>"
            } else if word.starts_with(|c: char| c.is_ascii_digit()) {
                "<number>"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `message` without its parenthesized `note` ("(exported as ...)" of a power link, "(contact
/// ..." of a connector that does not mate): an optional note a rule gives only where it has
/// something to add.
fn without_note(message: &str, note: &str) -> String {
    let mut text = message.to_string();
    while let Some(start) = text.find(note) {
        let end = text[start..]
            .find(')')
            .map_or(text.len(), |end| start + end + 1);
        text.replace_range(start..end, "");
    }
    text
}

fn outcome(runs: &[Run]) -> String {
    match runs.last() {
        Some(run) => format!("step {} exit {}:\n{}", runs.len() - 1, run.exit, run.output),
        None => "no command ran".into(),
    }
}

/// Check a run against `step`, `exit` and `contains`; the error names what differs.
fn check(runs: &[Run], steps: usize, expect: &Value, pinned_message: &str) -> Result<(), String> {
    let step = expect["step"].as_u64().unwrap() as usize;
    let exit = expect["exit"].as_i64().unwrap() as i32;
    if runs.len() != step + 1 {
        return Err(format!(
            "expected the run to end at step {step} of {steps}, but it ended at step {}",
            runs.len() - 1
        ));
    }
    for (index, run) in runs[..step].iter().enumerate() {
        if run.exit != 0 {
            return Err(format!(
                "step {index} should succeed but exited {}",
                run.exit
            ));
        }
    }
    let last = &runs[step];
    if last.exit != exit {
        return Err(format!("step {step} exited {}, expected {exit}", last.exit));
    }
    for needle in strings(expect, "contains") {
        if !last.output.contains(&needle) {
            return Err(format!("step {step} {pinned_message} {needle:?}"));
        }
    }
    Ok(())
}

#[test]
fn manifest_has_every_case_well_formed() {
    let manifest = manifest();
    assert_eq!(text(&manifest, "format"), "computwin.site-to-die-cases/v1");
    assert!(example().join(text(&manifest, "design")).is_file());
    let cases = manifest["cases"].as_array().expect("cases");
    let ids: Vec<&str> = cases.iter().map(|c| text(c, "id")).collect();
    assert_eq!(
        ids, IDS,
        "the manifest has exactly the cases A1 to A19, in order"
    );
    for case in cases {
        let id = text(case, "id");
        let status = text(case, "status");
        assert!(
            well_formed_status(status),
            "{id}: malformed status {status:?}"
        );
        assert!(!text(case, "work").is_empty(), "{id}: work is empty");
        assert!(
            example().join(design_of(case)).is_file(),
            "{id}: design is not a file"
        );
        assert!(
            !text(&case["variant"], "name").is_empty(),
            "{id}: variant has no name"
        );
        assert!(
            case["variant"]["edits"].is_array(),
            "{id}: variant has no edits list"
        );
        let steps = case["commands"].as_array().expect("commands").len();
        assert!(steps > 0, "{id}: no commands");
        assert!(
            case["commands"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c.is_array()),
            "{id}: each command is an argument list"
        );
        assert!(
            !text(&case["target"], "summary").is_empty(),
            "{id}: target has no summary"
        );
        // Every target is executable, pending or not.
        well_formed_expect(&case["target"]["expect"], steps)
            .unwrap_or_else(|e| panic!("{id}: target.expect: {e}"));
        let today = &case["today"];
        assert!(
            today["step"].as_u64().unwrap() < steps as u64,
            "{id}: today.step is not one of the commands"
        );
        assert!(today["exit"].is_i64(), "{id}: today.exit");
        assert!(
            today["rule"].is_null() || today["rule"].is_string(),
            "{id}: today.rule"
        );
        assert!(
            !strings(today, "contains").is_empty(),
            "{id}: today.contains is empty"
        );
        assert!(
            !text(today, "first_blocker").is_empty(),
            "{id}: today.first_blocker"
        );
        if let Some(partner) = case["pair"].as_str() {
            let other = cases
                .iter()
                .find(|c| text(c, "id") == partner)
                .expect("pair partner");
            assert_eq!(other["pair"], id, "{id}: pairing must be mutual");
        }
    }
    for (a, b) in PAIRS {
        let case = |id: &str| cases.iter().find(|c| text(c, "id") == id).unwrap();
        assert_eq!(case(a)["pair"], b, "{a} is paired with {b}");
        assert_eq!(case(b)["pair"], a, "{b} is paired with {a}");
    }
    assert_eq!(
        cases.iter().filter(|c| c["pair"].is_string()).count(),
        2 * PAIRS.len(),
        "only A2/A3, A4/A5, A7/A8 and A15/A16 are paired"
    );
}

#[test]
fn every_case_variant_applies_exactly_one_fault_to_the_reference() {
    // Each variant materializes deterministically, and its edit anchors occur exactly once.
    for case in manifest()["cases"].as_array().unwrap() {
        let dir = tempfile::tempdir().unwrap();
        materialize(case, dir.path());
    }
}

#[test]
fn cases_hold_their_status() {
    let manifest = manifest();
    let cases = manifest["cases"].as_array().unwrap();
    let mut failures = Vec::new();
    let mut passed: Vec<(&str, Vec<String>)> = Vec::new();
    for case in cases {
        let id = text(case, "id");
        let dir = tempfile::tempdir().unwrap();
        let design = materialize(case, dir.path());
        let runs = run_commands(case, &design, dir.path());
        let steps = case["commands"].as_array().unwrap().len();
        let status = text(case, "status");
        if status == "pass" {
            if let Err(e) = check(&runs, steps, &case["target"]["expect"], "does not contain") {
                failures.push(format!(
                    "{id} is `pass` but misses its target: {e}\n{}",
                    outcome(&runs)
                ));
            } else if case["pair"].is_string() {
                passed.push((id, failed_rules(&runs.last().unwrap().output)));
            }
        } else if let Err(e) = check(&runs, steps, &case["today"], "no longer contains") {
            failures.push(format!(
                "{id} is `{status}` but its outcome changed: {e}.\n\
                 If the tool now gives the target outcome, promote {id} to `pass`. Otherwise it \
                 now stops at a different unsupported construct: re-pin `today` to the outcome \
                 below and name the ticket that blocks it. A case is never demoted and its target \
                 never changes.\nActual {}",
                outcome(&runs)
            ));
        }
    }
    // Paired cases put one fault at two scales and fail with the same rule.
    for (a, b) in PAIRS {
        let find = |id: &str| {
            passed
                .iter()
                .find(|(i, _)| *i == id)
                .map(|(_, rules)| rules)
        };
        if let (Some(x), Some(y)) = (find(a), find(b)) {
            if x.is_empty() || x != y {
                failures.push(format!(
                    "{a} and {b} must fail with one rule, got {x:?} and {y:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

/// The failed `validate` rows of case `id`, by rule identifier, with the message of each.
fn failed_rows_of_case(id: &str) -> Vec<(String, String)> {
    let manifest = manifest();
    let case = manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| text(c, "id") == id)
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let design = materialize(case, dir.path());
    let runs = run_commands(case, &design, dir.path());
    let last = runs.last().unwrap();
    assert_eq!(last.exit, 1, "{id} must fail validation: {}", last.output);
    failed_rows(&last.output)
}

/// The paired cases put one fault at two scales and fail with ONE rule identifier, asserted
/// directly (RT-ARCH-799): a downstream power budget (A2 a PDU, A3 a regulator), a power link
/// that does not fit (A4 a PSU into a board, A5 a regulator into a die rail) and a connector
/// that does not mate (A7 fibers, A8 a USB receptacle, and a header against a footprint at board
/// scale) are each a named `validate` row, not a rejection of the build with prose. The pair
/// compares the identifier first and the message form second.
#[test]
fn paired_cases_fail_with_one_named_rule() {
    let rule_of = |id: &str| -> String {
        let rules = failed_rules_of_case(id);
        assert_eq!(rules.len(), 1, "{id} must fail with one rule: {rules:?}");
        rules[0].clone()
    };
    assert_eq!(rule_of("A2"), "P1:DownstreamPowerBudget");
    assert_eq!(rule_of("A3"), "P1:DownstreamPowerBudget");
    assert_eq!(rule_of("A4"), "P2:PowerLinkCompatibility");
    assert_eq!(rule_of("A5"), "P2:PowerLinkCompatibility");
    assert_eq!(rule_of("A7"), "MK7:ConnectorMating");
    assert_eq!(rule_of("A8"), "MK7:ConnectorMating");
    // The board-scale partner of A7 and A8: a header on a trace against a footprint with the
    // wrong pin function is the same rule.
    let (run, _dir) = validate_header("Pad2", PAD_SWAPPED);
    assert_eq!(
        failed_rules(&run.output),
        ["MK7:ConnectorMating"],
        "{}",
        run.output
    );
    // Three different rules: no two of them share an identifier.
    assert_ne!(rule_of("A2"), rule_of("A4"));
    assert_ne!(rule_of("A4"), rule_of("A7"));
    // Secondary, the message form: the budget of a PDU (A2) and of a regulator (A3), the power
    // link of a PSU into a board (A4) and of a regulator into a die (A5, A4 gives a wrapper note
    // that A5 has no occasion for) share one template each.
    let first = |id: &str| failed_rows_of_case(id)[0].1.clone();
    assert_eq!(template(&first("A2")), template(&first("A3")));
    assert_eq!(
        template(&without_note(&first("A4"), "(exported as ")),
        template(&first("A5"))
    );
    // And they are not the template of each other.
    assert_ne!(template(&first("A2")), template(&first("A4")));
    assert_ne!(template(&first("A4")), template(&first("A7")));
}

/// The distinct failed rules of case `id`.
fn failed_rules_of_case(id: &str) -> Vec<String> {
    let mut rules: Vec<String> = failed_rows_of_case(id)
        .into_iter()
        .map(|(r, _)| r)
        .collect();
    rules.sort();
    rules.dedup();
    rules
}

/// The unmodified `die-rtl` design (a package and its die, no rack and no computer) validates
/// and builds (RT-ARCH-799 slice G2a). The package is the root of its own hierarchy and owns the
/// die's topology, so no container above it is needed; the die's terminals, the package pins they
/// are exported to and the feedthrough between them are vertices and `InternalLink` edges, and
/// `trace` crosses a pin to its die terminal as one internal hop. Before this slice the design
/// stopped at "internal component pkg has no enclosing physical container to own it". It is
/// pinned as a base design and is not one of the A1-A14 cases.
#[test]
fn die_rtl_base_design_validates_builds_and_traces_a_pin_to_its_die() {
    let design = example().join("die-rtl/design.json");
    let run = |args: &[&std::ffi::OsStr]| {
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(args)
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        (output.status.code(), text)
    };
    let (code, text) = run(&["validate".as_ref(), design.as_os_str()]);
    assert_eq!(code, Some(0), "{text}");
    assert!(!text.contains("no enclosing physical container"), "{text}");

    let graph = tempfile::tempdir().unwrap();
    let graph = graph.path().join("die.graph");
    let (code, text) = run(&[
        "build".as_ref(),
        design.as_os_str(),
        "-o".as_ref(),
        graph.as_os_str(),
    ]);
    assert_eq!(code, Some(0), "{text}");
    // Two components, nine pins and nine die terminals as vertices, one feedthrough per pin.
    let (_, model) = crate::common::verified_model(&graph);
    assert_eq!(model.instances, 2);
    let (graph_ir, _index) = crate::common::graph_of_saved_model(&graph);
    assert_eq!((graph_ir.num_vertices(), graph_ir.num_edges()), (18, 9));
    let (code, text) = run(&[
        "-v".as_ref(),
        "trace".as_ref(),
        graph.as_os_str(),
        "--from".as_ref(),
        "pkg/A1".as_ref(),
        "--to".as_ref(),
        "pkg/die/clk".as_ref(),
    ]);
    assert_eq!(code, Some(0), "{text}");
    assert!(
        text.contains("Paths are relative to pkg/")
            && text.contains(" A1 -> die/clk  relation=internal-link owner=pkg link=pkg/export/A1"),
        "{text}"
    );
}

/// The two scales of a power failure (a PSU into a board input that is exported by a wrapper,
/// and a regulator into a die rail) have one message form once the wrapper's own note is cut,
/// and a different rule does not share it. The note is the only thing a test excuses.
#[test]
fn a_power_message_has_one_template_across_scales() {
    let psu =
        "power link SITE/h/node/psu_to_board: source SITE/h/node/psu/dc delivers 4750-5250 mV \
               but load SITE/h/node/board/buck/vin (exported as SITE/h/node/board/p12v) accepts \
               only 11400-12600 mV";
    let regulator = "power link SITE/h/board/core_supply: source SITE/h/buck/vout delivers \
                     1045-1155 mV but load SITE/h/pkg/die/vdd accepts only 855-945 mV";
    assert_ne!(
        template(psu),
        template(regulator),
        "the note is not excused silently"
    );
    assert_eq!(
        template(&without_note(psu, "(exported as ")),
        template(regulator)
    );
    let mating = "incompatible or missing connector at SITE/tor/p0: face connector Mpo12 does not \
                  mate conductor SITE/c connector LcDuplex";
    assert_ne!(template(psu), template(mating));
    // Two mating failures that differ in a contact note are two different messages.
    let contact = format!("{mating} (contact 1 is d_plus on A but d_minus on B)");
    assert_ne!(template(mating), template(&contact));
    assert_eq!(
        template(mating),
        template(&without_note(&contact, "(contact "))
    );
}

/// The management host reaches every board through its USB hub part, and the recovery interfaces are
/// not `required`, so the unmodified reference validates and a removed recovery cable is reported by
/// the recovery domain's hop obligation (the template a NIC that is cut off from its domain gets),
/// not as a required endpoint (RT-ARCH-799, A12).
#[test]
fn the_reference_validates_and_a_removed_recovery_cable_fails_its_domain() {
    let cases = manifest();
    let case = cases["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| text(c, "id") == "A12")
        .unwrap();
    // The unmodified reference, with the fault of no case.
    let mut reference = case.clone();
    reference["variant"]["edits"] = Value::Array(Vec::new());
    let dir = tempfile::tempdir().unwrap();
    let design = materialize(&reference, dir.path());
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["validate".as_ref(), design.as_os_str()])
        .output()
        .unwrap();
    let text_out = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(output.status.code(), Some(0), "{text_out}");
    assert!(
        text_out.contains(
            "all members reach each other within 3 declared domain(s): data: 4 NICs, power: 5 \
             power terminals, recovery: 24 JTAG/USB endpoints"
        ),
        "{text_out}"
    );

    let dir = tempfile::tempdir().unwrap();
    let design = materialize(case, dir.path());
    let runs = run_commands(case, &design, dir.path());
    let last = runs.last().unwrap();
    assert_eq!(last.exit, 1, "{}", last.output);
    assert!(
        last.output
            .contains("RT_REACHABILITY_TERMINALS: hop domain domain:recovery: required terminals")
            && last
                .output
                .contains("are unreachable (not a finite hop distance)"),
        "{}",
        last.output
    );
    assert!(
        !last.output.contains("required physical endpoint"),
        "{}",
        last.output
    );
}

/// What a rejection by a reachability domain says, with the names that differ between two domains
/// taken out: the line of the Tcl clause, the domain, and every path. Two domains that reject for
/// one reason have one form.
fn domain_failure_form(run: &Run) -> String {
    error_line(run)
        .split_whitespace()
        .map(|word| {
            if word.starts_with("constraints.tcl:") {
                "constraints.tcl:<line>"
            } else if word.starts_with("domain:") {
                "domain:<name>"
            } else if word.contains('/') {
                "<path>"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A12 at the die (RT-ARCH-799, skeptic finding 4): the die's JTAG pins are members of the
/// `recovery` domain and nothing on the way to them is a `required` endpoint, so cutting a JTAG
/// trace fails the domain, naming the die's pin, and a server that loses its data link fails its
/// own domain the same way. The two are compared with each other in this design, not with a
/// string: one reachability rule, whether the lost link is a NIC's or a die's.
#[test]
fn a_die_losing_its_recovery_link_fails_as_a_server_losing_its_data_link_does() {
    let (cut_recovery, _a) = validate_reference_with(&[(
        "design.v",
        "st_trace_jtag tck_trace(.a(tck), .b(ball_tck));",
        "",
    )]);
    let recovery = error_line(&cut_recovery);
    assert!(
        recovery.contains("hop domain domain:recovery: required terminals")
            && recovery.contains("/pkg/die/tck are unreachable (not a finite hop distance)"),
        "{recovery}"
    );
    let (cut_data, _b) = validate_reference_with(&[(
        "design.v",
        "st_fiber #(.LENGTH_MM(1500)) nic_to_tor(.a(node_nic), .b(p[n]));",
        "",
    )]);
    let data = error_line(&cut_data);
    assert!(
        data.contains("hop domain domain:data: required terminals")
            && data.contains("are unreachable (not a finite hop distance)"),
        "{data}"
    );
    for message in [&recovery, &data] {
        assert!(!message.contains("required physical endpoint"), "{message}");
    }
    assert_eq!(
        domain_failure_form(&cut_recovery),
        domain_failure_form(&cut_data),
        "{recovery}\n{data}"
    );
}

/// A die port bound to two balls fails naming both balls and the port (RT-ARCH-799, finding 7).
#[test]
fn a_die_port_bound_to_two_balls_names_both_balls() {
    let (run, _dir) = validate_reference_with(&[(
        "package.json",
        r#"{"id": "B1", "modes": ["eth1g"], "export": {"instance": ["die"], "interface": "rx", "bit": 0}}"#,
        r#"{"id": "B1", "modes": ["eth1g"], "export": {"instance": ["die"], "interface": "tx", "bit": 0}}"#,
    )]);
    let error = error_line(&run);
    assert!(
        error.contains("terminals B1 and B2 both export die/tx bit 0"),
        "{error}"
    );
}

/// A removed rail or power cord reports the lost load, never the generic required-endpoint form
/// and never the source that now feeds nothing (RT-ARCH-799, finding 7). With the power domain of
/// the reference, the failure is the domain's own: the die supply pin that no longer reaches the
/// feed. Without a domain it is the power rule's own row, `P3:PowerLoadSourced`, naming the load
/// that lost its source.
#[test]
fn a_removed_rail_or_cord_names_the_load_that_lost_it() {
    let rail = (
        "design.v",
        "st_rail core_supply(.a(core_rail), .b(ball_vdd));",
        "",
    );
    let cord = (
        "design.v",
        "st_cord node_cord(.a(pdu_out[n]), .b(node_ac));",
        "",
    );
    // With the power domain: the domain names the die supply pin that is cut off.
    for edit in [rail, cord] {
        let (run, _dir) = validate_reference_with(&[edit]);
        let error = error_line(&run);
        assert!(
            error.contains("hop domain domain:power")
                && error.contains("/nodes[0]/node/board/pkg/die/vdd"),
            "{error}"
        );
        assert!(!error.contains("required physical endpoint"), "{error}");
        assert!(
            !error.contains("buck/vout") && !error.contains("pdu/out"),
            "{error}"
        );
    }
    // Without it: the power rule's own row, one per load that lost its source.
    let no_domain = [
        ("constraints.tcl", "create_network_domain power\n", ""),
        (
            "constraints.tcl",
            "set_property RT_REACHABILITY_TERMINALS $rail [get_domains power]\n",
            "",
        ),
    ];
    let (run, dir) = validate_reference_with(&[no_domain[0], no_domain[1], rail]);
    assert_conductor_rows(&dir.path().join("design.json"), Some("P3:PowerLoadSourced"));
    assert_eq!(run.exit, 1, "{}", run.output);
    let rows: Vec<_> = failed_rows(&run.output)
        .into_iter()
        .filter(|(rule, _)| rule == "P3:PowerLoadSourced")
        .collect();
    // One die per node, four nodes.
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert!(
        rows[0].1.starts_with(
            "power load SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/vdd has no source"
        ),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .all(|(_, message)| !message.contains("buck/vout")),
        "{rows:?}"
    );
    assert!(
        !run.output.contains("required physical endpoint"),
        "{}",
        run.output
    );
    let (run, dir) = validate_reference_with(&[no_domain[0], no_domain[1], cord]);
    assert_conductor_rows(&dir.path().join("design.json"), Some("P3:PowerLoadSourced"));
    assert_eq!(run.exit, 1, "{}", run.output);
    let rows: Vec<_> = failed_rows(&run.output)
        .into_iter()
        .filter(|(rule, _)| rule == "P3:PowerLoadSourced")
        .collect();
    // The PSU of each of the four nodes lost its cord; no row names the PDU that now feeds less.
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert!(
        rows.iter().any(|(_, message)| message.starts_with(
            "power load SITE/hall/row/racks[0]/rack/nodes[0]/node/psu/ac has no source"
        )),
        "{rows:?}"
    );
    assert!(
        rows.iter().all(|(_, message)| !message.contains("pdu/out")),
        "{rows:?}"
    );
    assert!(
        !run.output.contains("required physical endpoint"),
        "{}",
        run.output
    );
}

/// `simulate --fail-vertex` on a whole board or die (RT-ARCH-799, finding 7): the loads inside the
/// failed device are listed apart from the ones the failure cuts off, since the die's own supply
/// pin goes down with its board. A device with no load inside lists none, and in the same form.
#[test]
fn failing_a_whole_board_or_die_lists_the_loads_lost() {
    let manifest = manifest();
    let case = manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| text(c, "id") == "A6")
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let design = materialize(case, dir.path());
    let built = run_commands(
        &serde_json::json!({"commands": [["build", "{design}", "-o", "{graph}"]]}),
        &design,
        dir.path(),
    );
    assert_eq!(built[0].exit, 0, "{}", built[0].output);
    let graph = dir.path().join("site-to-die.graph");
    let fail = |path: &str| -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["simulate".as_ref(), graph.as_os_str()])
            .args(["--fail-vertex", path])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0));
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    // The loads a report lists as failed with the device.
    let with_device = |report: &str| -> Vec<String> {
        listed_terminals(
            report,
            "Devices that failed with it and so lost their source",
        )
    };
    let board = "SITE/hall/row/racks[0]/rack/nodes[0]/node/board";
    // The die's supply pin goes down with its board, with the die's JTAG pins that are members
    // of the recovery domain; nothing of the other node is listed.
    let die = format!("{board}/pkg/die/");
    let on_board = fail(board);
    let listed = with_device(&on_board);
    assert!(listed.contains(&die_supply(0, 0)), "{on_board}");
    assert!(
        listed.iter().all(|path| path.starts_with(&die)),
        "{on_board}"
    );
    assert!(lost_loads(&on_board).is_empty(), "{on_board}");
    let on_die = fail(&format!("{board}/pkg/die"));
    assert_eq!(with_device(&on_die), listed, "{on_die}");
    // A device with no load inside it loses the loads behind it, listed as before, and none here.
    let on_pdu = fail("SITE/hall/row/racks[0]/rack/pdu");
    assert!(with_device(&on_pdu).is_empty(), "{on_pdu}");
    assert_eq!(
        lost_loads(&on_pdu),
        [die_supply(0, 0), die_supply(0, 1)],
        "{on_pdu}"
    );
    assert!(
        !on_pdu.contains("failed with it and so lost their source"),
        "{on_pdu}"
    );
    // The loads of the whole board's neighbour survive: failing a die does not list its twin.
    assert!(!on_die.contains(&die_supply(0, 1)), "{on_die}");
}

/// A copy of case A13 whose one edit replaces the trace `length` fact with `fact` (or leaves the
/// reference unedited for `None`), run through its own commands.
fn trace_length_run(fact: Option<&str>) -> (Vec<Run>, PathBuf, tempfile::TempDir) {
    let manifest = manifest();
    let mut case = manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| text(c, "id") == "A13")
        .unwrap()
        .clone();
    case["variant"]["edits"][0]["replace"] = match fact {
        Some(fact) => format!("\"facts\": {{\"length\": {fact}}}").into(),
        None => case["variant"]["edits"][0]["find"].clone(),
    };
    let dir = tempfile::tempdir().unwrap();
    let design = materialize(&case, dir.path());
    let runs = run_commands(&case, &design, dir.path());
    let graph = dir.path().join("site-to-die.graph");
    (runs, graph, dir)
}

fn saved_cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
    command.env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys");
    command
}

fn persisted_fabric(graph: &Path) -> Value {
    let (_, stored) = crate::common::verified_model(graph);
    serde_json::to_value(stored.flat_view().unwrap().fabric).unwrap()
}

fn assert_sealed_formats(graph: &Path, fabric: &Value) {
    let output = saved_cli().arg("inspect").arg(graph).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let inspect: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(inspect["format"], "computwin.model.v1");
    assert_eq!(fabric["format"], "computwin.fabric-def.v1");
}

fn link_components(model: &Value) -> Vec<&Value> {
    model["internal_topology"]["instances"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|i| i["topology"]["components"].as_array().unwrap())
        .filter(|c| c["kind"] == "internal_link" && c["id"].as_str().unwrap().ends_with("_cap"))
        .collect()
}

/// A1 (RT-ARCH-799, skeptic findings 1 and 2): the trace from one die to the die in the other rack
/// crosses the die, the package ball, the board trace and the cable, each as a hop of its own. The
/// ball is the package's terminal that the trace attaches to, and die port to ball is the
/// package's own link; a board trace is one line with its exact length; the total covers every
/// conductor with a known length.
#[test]
fn the_reference_trace_crosses_die_ball_board_trace_and_cable_with_exact_lengths() {
    let manifest = manifest();
    let case = manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| text(c, "id") == "A1")
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let design = materialize(case, dir.path());
    let runs = run_commands(case, &design, dir.path());
    assert_eq!(runs.len(), 3, "{}", outcome(&runs));
    // The attachment hops, the package ball among them, are printed with --verbose, and the
    // paths are relative to the prefix the hops share.
    let trace_command: Vec<String> = case["commands"][2]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            a.as_str().unwrap().replace(
                "{graph}",
                dir.path().join("site-to-die.graph").to_str().unwrap(),
            )
        })
        .collect();
    let verbose = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("-v")
        .args(&trace_command)
        .output()
        .unwrap();
    let trace = &String::from_utf8_lossy(&verbose.stdout).into_owned();
    let prefix = trace
        .lines()
        .find_map(|l| l.trim().strip_prefix("Paths are relative to "))
        .expect("the trace names the prefix its paths are relative to");
    let rel = |path: &str| path.strip_prefix(prefix).unwrap_or(path).to_owned();
    let board = &rel("SITE/hall/row/racks[0]/rack/nodes[0]/node/board");
    let far = &rel("SITE/hall/row/racks[1]/rack/nodes[0]/node/board");
    let hops: Vec<&str> = trace.lines().filter(|l| l.contains(" -> ")).collect();
    let hop = |from: &str, to: &str| -> Vec<&str> {
        hops.iter()
            .copied()
            .filter(|l| l.contains(&format!(" {from} -> {to} ")))
            .collect()
    };

    // The die port to the ball is the package's own link.
    let ball = hop(&format!("{board}/pkg/die/tx"), &format!("{board}/pkg/B2"));
    assert_eq!(ball.len(), 1, "{trace}");
    assert!(
        ball[0].contains("relation=internal-link") && ball[0].contains("/pkg/export/B2"),
        "{}",
        ball[0]
    );
    // The board trace attaches to the ball, not to the die behind it.
    assert_eq!(
        hop(&format!("{board}/pkg/B2"), &format!("{board}/tx_to_cap/a")).len(),
        1,
        "{trace}"
    );
    assert!(
        hop(
            &format!("{board}/pkg/die/tx"),
            &format!("{board}/tx_to_cap/a")
        )
        .is_empty(),
        "{trace}"
    );
    // The far die is reached through its own ball.
    assert_eq!(
        hop(&format!("{far}/rx_to_cap/a"), &format!("{far}/pkg/B1")).len(),
        1,
        "{trace}"
    );
    assert_eq!(
        hop(&format!("{far}/pkg/B1"), &format!("{far}/pkg/die/rx")).len(),
        1,
        "{trace}"
    );
    // One line per conductor, with its medium and its exact length, once.
    for trace_name in ["tx_to_cap", "tx_to_cage"] {
        let lines: Vec<&&str> = hops
            .iter()
            .filter(|l| l.contains(&format!("conductor={board}/{trace_name} ")))
            .collect();
        assert_eq!(lines.len(), 1, "{trace_name}: {trace}");
        assert!(
            lines[0].ends_with(" medium=ethernet length=25 mm"),
            "{}",
            lines[0]
        );
        assert!(
            !trace.contains(&format!(
                "internal-forwarding owner=SITE/hall/row/racks[0]/rack/nodes[0]/node/board/{trace_name}"
            )),
            "{trace}"
        );
    }
    // The three cables of the path.
    let cables: Vec<&&str> = hops.iter().filter(|l| l.contains(" cable=")).collect();
    assert_eq!(cables.len(), 3, "{trace}");
    for (cable, length) in cables.iter().zip(["1.5 m", "6 m", "1.5 m"]) {
        assert!(
            cable.contains("medium=fiber") && cable.contains(&format!("length={length} ")),
            "{cable}"
        );
    }
    // Three cables (9 m) and four traces (100 mm) are every conductor of the path.
    assert!(
        trace.contains("Conductor length: 9.1 m (7 conductors, 0 of unknown length)"),
        "{trace}"
    );
}

/// RT-ARCH-802: the shipped rack-to-chip PCIe switch says `forwarding`, so a trace goes from a
/// NIC's PCIe terminal through the switch to the CPU die's PCIe terminal. A NIC, a die and a CPU
/// package say nothing, so a trace that needs one of them to forward still stops.
#[test]
fn rack_to_chip_traces_a_nic_through_the_pcie_switch_to_the_cpu_die() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("rack.graph");
    let design =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/rack-to-chip/design.v");
    let built = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(&design)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let socket = "rack/servers[0]/host/hardware/sockets[0]/socket";
    let trace = |from: &str, to: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["-v", "trace"])
            .arg(&graph)
            .args([
                "--from",
                &format!("{socket}/{from}"),
                "--to",
                &format!("{socket}/{to}"),
            ])
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.success(), text)
    };
    let (ok, text) = trace("nic/pcie", "cpu/die/pcie");
    assert!(ok, "{text}");
    let hops: Vec<&str> = text
        .lines()
        .filter(|l| l.trim_start().starts_with(|c: char| c.is_ascii_digit()) && l.contains(" -> "))
        .collect();
    let through_hub = [
        "pcie_switch/nic -> pcie_switch#net  relation=internal-forwarding",
        "pcie_switch#net -> pcie_switch/upstream  relation=internal-forwarding",
    ];
    for hop in through_hub {
        assert!(hops.iter().any(|l| l.contains(hop)), "{hop}: {text}");
    }
    assert!(
        hops.first()
            .is_some_and(|l| l.contains("nic/pcie -> nic_link/b"))
            && hops
                .last()
                .is_some_and(|l| l.contains("upstream/a -> cpu/die/pcie")),
        "{text}"
    );
    // A NIC, a die and a CPU package do not forward: each trace needs one to pass its own
    // terminals and stops.
    for (from, to) in [
        ("nic/pcie", "nic0"),
        ("cpu/die/pcie", "cpu/die/memory0"),
        ("cpu/pcie", "cpu/memory0"),
    ] {
        let (ok, text) = trace(from, to);
        assert!(
            !ok && text.contains("no path between"),
            "{from} -> {to}: {text}"
        );
    }
}

/// A board trace carries a length as a cable does (RT-ARCH-799, A13): exact, from any length unit,
/// into the persisted model, and printed by `trace` at the hops through the trace.
#[test]
fn a_known_trace_length_survives_build_model_and_trace() {
    let (runs, graph, _dir) = trace_length_run(Some(
        "{\"value\": {\"literal\": 2}, \"unit\": \"centimeters\"}",
    ));
    assert_eq!(runs.len(), 2, "{}", outcome(&runs));
    assert_eq!(runs[1].exit, 0, "{}", runs[1].output);
    let model = persisted_fabric(&graph);
    assert_sealed_formats(&graph, &model);
    let links = link_components(&model);
    assert_eq!(links.len(), 8);
    assert!(links
        .iter()
        .all(|c| c["length_nm"] == 20_000_000 && c.get("length_unknown").is_none()));
    // The trace prints one line for the conductor, with its length once (not on the two
    // forwarding hops through it).
    let hops: Vec<&str> = runs[1]
        .output
        .lines()
        .filter(|l| l.contains("tx_to_cap") && l.contains("conductor="))
        .collect();
    assert_eq!(hops.len(), 1, "{}", runs[1].output);
    assert!(
        hops[0].ends_with(" medium=ethernet length=20 mm"),
        "{hops:?}"
    );
    assert!(
        !runs[1]
            .output
            .lines()
            .any(|l| l.contains("tx_to_cap") && l.contains("internal-forwarding")),
        "{}",
        runs[1].output
    );
}

#[test]
fn an_unknown_trace_length_keeps_its_reason_in_the_model_and_the_trace() {
    // The unedited reference states 25 mm.
    let (runs, _, _dir) = trace_length_run(None);
    assert!(
        runs[1].output.contains("length=25 mm"),
        "{}",
        runs[1].output
    );
    let (runs, graph, _dir) = trace_length_run(Some(
        "{\"value\": {\"unknown\": \"routed length not measured\"}, \"unit\": \"millimeters\"}",
    ));
    let model = persisted_fabric(&graph);
    let links = link_components(&model);
    assert!(links.iter().all(|c| {
        c["length_unknown"] == "routed length not measured" && c.get("length_nm").is_none()
    }));
    // The total covers every conductor of known length and says how many are not counted: the
    // three cables, 9 m, and the four board traces of the path, which are unknown.
    assert!(
        runs[1]
            .output
            .contains("Conductor length: 9 m (7 conductors, 4 of unknown length, not counted)"),
        "{}",
        runs[1].output
    );
    assert!(
        runs[1]
            .output
            .contains("length=unknown (routed length not measured)"),
        "{}",
        runs[1].output
    );
}

#[test]
fn a_zero_or_reasonless_trace_length_is_rejected_as_a_cable_length_is() {
    let (runs, _, _dir) = trace_length_run(Some(
        "{\"value\": {\"literal\": 0}, \"unit\": \"millimeters\"}",
    ));
    assert_eq!(runs.last().unwrap().exit, 1);
    assert!(
        runs.last()
            .unwrap()
            .output
            .contains("length must be positive"),
        "{}",
        runs.last().unwrap().output
    );
    let (runs, _, _dir) = trace_length_run(Some(
        "{\"value\": {\"unknown\": \"\"}, \"unit\": \"millimeters\"}",
    ));
    assert_eq!(
        runs.last().unwrap().exit,
        1,
        "{}",
        runs.last().unwrap().output
    );
}

/// The standalone die's flat build keeps the v1 system-model and FabricDef formats without
/// an internal-link length (RT-ARCH-799).
#[test]
fn a_design_without_a_link_length_is_written_in_the_same_formats() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("die.graph");
    let design = example().join("die-rtl/design.json");
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args([
            "build".as_ref(),
            design.as_os_str(),
            "-o".as_ref(),
            graph.as_os_str(),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let fabric = persisted_fabric(&graph);
    assert_sealed_formats(&graph, &fabric);
    let (anchored_seal, _) = crate::common::verified_model(&graph);
    crate::common::assert_source_anchor_rebuilds(&design, &anchored_seal);
    assert!(fabric["connections"].as_array().unwrap().is_empty());
}

/// The dies of the reference, by the supply terminal each carries (the loads of the power domain).
fn die_supply(rack: usize, node: usize) -> String {
    format!("SITE/hall/row/racks[{rack}]/rack/nodes[{node}]/node/board/pkg/die/vdd")
}

/// The terminals a report lists under the line that holds `heading`: each indented line is a
/// device, then its terminals (`DEVICE: t0, t1`), read back as full terminal paths.
fn listed_terminals(report: &str, heading: &str) -> Vec<String> {
    report
        .lines()
        .skip_while(|line| !line.contains(heading))
        .skip(1)
        .take_while(|line| line.starts_with("    "))
        .flat_map(|line| {
            let (device, terminals) = line.trim().split_once(": ").expect("DEVICE: terminals");
            terminals
                .split(", ")
                .map(|terminal| format!("{device}/{terminal}"))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The loads a report lists as lost: the terminals under its "lost every member" line.
fn lost_loads(report: &str) -> Vec<String> {
    report
        .lines()
        .skip_while(|line| {
            !line
                .trim_start()
                .starts_with("Domain members that lost every member they depended on:")
        })
        .skip(1)
        .take_while(|line| line.starts_with("    "))
        .map(|line| line.trim().to_owned())
        .collect()
}

/// `simulate --fail-vertex` on a device (RT-ARCH-387, RT-ARCH-742, RT-ARCH-799, A6): the PDU of
/// one rack, then the regulator of one board, give one report form and list the loads they lose
/// down to the dies, and a failure higher up (the UPS) loses every die. The loads are the members
/// of the `power` domain that lost their source: the feed's output is the source, the dies'
/// supply pins are the loads, and a die that still has its source is not listed although it can no
/// longer reach the dies that lost theirs.
#[test]
fn failing_a_device_lists_the_loads_it_loses_down_to_the_dies() {
    let manifest = manifest();
    let case = manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| text(c, "id") == "A6")
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let design = materialize(case, dir.path());
    let runs = run_commands(case, &design, dir.path());
    assert_eq!(runs.len(), 3, "{}", outcome(&runs));
    for run in &runs {
        assert_eq!(run.exit, 0, "{}", run.output);
    }
    let (pdu, regulator) = (&runs[1].output, &runs[2].output);

    assert_eq!(
        lost_loads(pdu),
        [die_supply(0, 0), die_supply(0, 1)],
        "{pdu}"
    );
    assert_eq!(lost_loads(regulator), [die_supply(0, 0)], "{regulator}");
    // The same report form: every line has the same template, whatever the device.
    let form = |report: &str| -> Vec<String> {
        report
            .lines()
            .filter(|line| !line.contains("INFO") && !line.contains("Time:"))
            .map(|line| {
                line.split(':')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_string()
            })
            .filter(|line| !line.starts_with("SITE/") && !line.starts_with("Failing vertex"))
            .collect()
    };
    assert_eq!(form(pdu), form(regulator));
    // The graph counts are printed with --verbose: a device is every vertex it and its parts
    // own: a PDU has its feed, outputs and hub, a regulator its input, output and hub.
    let verbose = |path: &str| -> String {
        let graph = dir.path().join("site-to-die.graph");
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["-v".as_ref(), "simulate".as_ref(), graph.as_os_str()])
            .args(["--fail-vertex", path])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let (pdu, regulator) = (
        verbose("SITE/hall/row/racks[0]/rack/pdu"),
        verbose("SITE/hall/row/racks[0]/rack/nodes[0]/node/board/buck"),
    );
    let (pdu, regulator) = (&pdu, &regulator);
    assert!(pdu.contains("Failed GraphIR vertices:"), "{pdu}");
    let count = |report: &str| -> usize {
        report
            .lines()
            .find_map(|line| line.trim().strip_prefix("Failed GraphIR vertices: "))
            .unwrap()
            .parse()
            .unwrap()
    };
    assert_eq!(count(pdu), 5, "{pdu}");
    assert_eq!(count(regulator), 3, "{regulator}");

    let graph = dir.path().join("site-to-die.graph");
    let ups = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["simulate".as_ref(), graph.as_os_str()])
        .args(["--fail-vertex", "SITE/ups"])
        .output()
        .unwrap();
    let ups = String::from_utf8_lossy(&ups.stdout).into_owned();
    let all: Vec<String> = (0..2)
        .flat_map(|r| (0..2).map(move |n| die_supply(r, n)))
        .collect();
    assert_eq!(lost_loads(&ups), all, "{ups}");

    // A vertex path still fails that vertex alone, and a path that is neither says so.
    let one = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["-v".as_ref(), "simulate".as_ref(), graph.as_os_str()])
        .args(["--fail-vertex", "SITE/hall/row/racks[0]/rack/pdu/out0"])
        .output()
        .unwrap();
    let one = String::from_utf8_lossy(&one.stdout).into_owned();
    assert!(one.contains("Failed GraphIR vertices: 1"), "{one}");
    assert_eq!(lost_loads(&one), [die_supply(0, 0)], "{one}");
    let none = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["simulate".as_ref(), graph.as_os_str()])
        .args(["--fail-vertex", "SITE/hall/row/racks[0]/rack/psu"])
        .output()
        .unwrap();
    assert_eq!(none.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&none.stderr)
            .contains("Vertex not found: SITE/hall/row/racks[0]/rack/psu"),
        "{}",
        String::from_utf8_lossy(&none.stderr)
    );
}

/// A PDU loaded over its limit (A2) and a board regulator loaded over its limit (A3) fail with one
/// rule and one message form (RT-ARCH-387, RT-ARCH-799): the load downstream of a terminal fits
/// its current limit, whatever the scale. The numbers are exact, at the low bound of the voltage
/// range, where a constant-power load draws most (RT-ARCH-799 skeptic finding 6): the PDU's two
/// PSUs (180 W each) and the switch (60 W) at 200 V are 2100 mA rounded up; the die's 13.5 W at
/// 855 mV is 15790 mA.
#[test]
fn a_pdu_and_a_regulator_over_their_limits_fail_with_one_message() {
    let messages_of = |id: &str| -> Vec<String> {
        let rows = failed_rows_of_case(id);
        assert!(
            rows.iter()
                .all(|(rule, _)| rule == "P1:DownstreamPowerBudget"),
            "{id}: {rows:?}"
        );
        rows.into_iter().map(|(_, message)| message).collect()
    };
    // The reference has two racks, so the PDU of each fails, and the regulator of each node.
    let pdu = messages_of("A2");
    let regulator = messages_of("A3");
    assert_eq!(pdu.len(), 2, "{pdu:?}");
    assert_eq!(regulator.len(), 4, "{regulator:?}");
    assert_eq!(
        pdu[0],
        "downstream power budget at SITE/hall/row/racks[0]/rack/pdu/feed: the load behind it, \
         420000 mW, draws 2100 mA at 200000 mV, over its 300 mA limit"
    );
    assert_eq!(
        regulator[0],
        "downstream power budget at SITE/hall/row/racks[0]/rack/nodes[0]/node/board/buck/vout: \
         the load behind it, 13500 mW, draws 15790 mA at 855 mV, over its 1000 mA limit"
    );
    assert_eq!(template(&pdu[0]), template(&regulator[0]));
    // A limit between the current at the middle of the range (15000 mA) and at its low bound
    // (15790 mA) is exceeded: the budget never understates the current.
    let manifest = manifest();
    let case = manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| text(c, "id") == "A3")
        .unwrap();
    let mut between = case.clone();
    let replace = &mut between["variant"]["edits"][0]["replace"];
    *replace = replace.as_str().unwrap().replace("1000", "15500").into();
    let dir = tempfile::tempdir().unwrap();
    let design = materialize(&between, dir.path());
    let runs = run_commands(&between, &design, dir.path());
    assert_eq!(runs.last().unwrap().exit, 1, "{}", outcome(&runs));
    assert!(
        failed_rows(&runs.last().unwrap().output)
            .iter()
            .any(|(rule, message)| rule == "P1:DownstreamPowerBudget"
                && message.contains("draws 15790 mA at 855 mV, over its 15500 mA limit")),
        "{}",
        outcome(&runs)
    );
}

/// The capacity of the three places a vendor's parts add to the power chain, each one step over
/// (RT-ARCH-387): an outlet of the PDU (A15), the cord on it (A16) and the input of the UPS (A17).
/// The numbers are exact, at the low bound of the voltage the source delivers: a node's 180 W at
/// the PDU's 200 V is 900 mA, the two PDUs' 840 W at the UPS input's supplied 230 V are 3653 mA rounded up.
/// Each fails with the one rule and the one message form of A2 and A3 (a PDU input and a board
/// regulator), and passes at its exact boundary.
#[test]
fn an_outlet_a_cord_and_the_ups_input_over_their_limits_fail_with_the_one_message_of_a_pdu() {
    let a2 = failed_rows_of_case("A2");
    let form = template(&a2[0].1);
    for (id, subject, draw, limit) in [
        (
            "A15",
            "SITE/hall/row/racks[0]/rack/pdu/out0",
            "the load behind it, 180000 mW, draws 900 mA at 200000 mV",
            "899",
        ),
        (
            "A16",
            "SITE/hall/row/racks[0]/rack/nodes[0]/node_cord",
            "the load behind it, 180000 mW, draws 900 mA at 200000 mV",
            "899",
        ),
        (
            "A17",
            "SITE/ups/feed",
            "the load behind it, 840000 mW, draws 3653 mA at 230000 mV",
            "3652",
        ),
    ] {
        let rows = failed_rows_of_case(id);
        assert!(
            rows.iter()
                .all(|(rule, _)| rule == "P1:DownstreamPowerBudget"),
            "{id}: {rows:?}"
        );
        let expected =
            format!("downstream power budget at {subject}: {draw}, over its {limit} mA limit");
        assert!(
            rows.iter().any(|(_, m)| *m == expected),
            "{id}: {expected}\n{rows:?}"
        );
        assert!(
            rows.iter().all(|(_, m)| template(m) == form),
            "{id}: {rows:?}"
        );
    }
    // At the boundary each limit holds.
    for (file, find, replace) in [
        (
            "power.json",
            r#"{"id": "pdu_out", "protocol": "power", "voltage_min_mv": 200000, "voltage_max_mv": 240000, "current_limit_ma": 10000}"#,
            r#"{"id": "pdu_out", "protocol": "power", "voltage_min_mv": 200000, "voltage_max_mv": 240000, "current_limit_ma": 900}"#,
        ),
        (
            "power.json",
            r#""current_rating": {"value": {"literal": 10000}, "unit": "milliamps"}"#,
            r#""current_rating": {"value": {"literal": 900}, "unit": "milliamps"}"#,
        ),
        (
            "power.json",
            r#"{"id": "ups_in", "protocol": "power", "voltage_min_mv": 176000, "voltage_max_mv": 276000, "current_limit_ma": 16000}"#,
            r#"{"id": "ups_in", "protocol": "power", "voltage_min_mv": 176000, "voltage_max_mv": 276000, "current_limit_ma": 3653}"#,
        ),
    ] {
        let (run, _dir) = validate_reference_with(&[(file, find, replace)]);
        assert_eq!(run.exit, 0, "{replace}: {}", run.output);
    }
}

/// A designer's circuit budget below what the equipment is rated for (a derating) is enforced:
/// `RT_POWER_MEMBERS` and `RT_MAX_POWER_MILLIWATTS` on a rack cap its two PSUs at 360 W, and one
/// milliwatt less fails by name (A18); at 360 W the design validates.
#[test]
fn a_circuit_budget_below_the_equipment_rating_is_enforced_on_the_power_chain() {
    let manifest = manifest();
    let case = manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| text(c, "id") == "A18")
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let design = materialize(case, dir.path());
    let runs = run_commands(case, &design, dir.path());
    let last = runs.last().unwrap();
    assert_eq!(last.exit, 1, "{}", outcome(&runs));
    assert!(
        last.output
            .contains("power budget SITE/hall/row/racks[0]/rack")
            && last.output.contains("uses 360000 mW, exceeding 359999 mW"),
        "{}",
        outcome(&runs)
    );
    let block = budget_block(360000);
    let (run, _dir) = validate_reference_with(&[("constraints.tcl", "# Board as built:", &block)]);
    assert_eq!(run.exit, 0, "{}", run.output);
}

/// The Tcl of a circuit budget on the first rack: its two PSUs, capped at `cap` milliwatts.
fn budget_block(cap: u64) -> String {
    format!(
        "set members {{}}\n\
         lappend members {{*}}[get_cells {{SITE/hall/row/racks[0]/rack/nodes[0]/node/psu}}]\n\
         lappend members {{*}}[get_cells {{SITE/hall/row/racks[0]/rack/nodes[1]/node/psu}}]\n\
         set_property RT_POWER_MEMBERS $members [get_cells {{SITE/hall/row/racks[0]/rack}}]\n\
         set_property RT_MAX_POWER_MILLIWATTS {cap} [get_cells {{SITE/hall/row/racks[0]/rack}}]\n\
         # Board as built:"
    )
}

/// A PDU whose input accepts less than the cord that feeds it delivers, and a rack that promises
/// more than the PDU it exports, are one rule and one message form with a PSU that is fed the
/// wrong voltage (RT-ARCH-799, finding 7): the export of a wrapper is a link like a cord, so the
/// rack's export check no longer has a message of its own.
#[test]
fn a_pdu_input_voltage_mismatch_is_the_power_link_rule_with_one_message() {
    let (run, _dir) = validate_reference_with(&[(
        "power.json",
        r#"{"id": "pdu_in", "protocol": "power", "voltage_min_mv": 200000, "voltage_max_mv": 240000, "current_limit_ma": 16000}"#,
        r#"{"id": "pdu_in", "protocol": "power", "voltage_min_mv": 100000, "voltage_max_mv": 120000, "current_limit_ma": 16000}"#,
    )]);
    assert_eq!(run.exit, 1, "{}", run.output);
    assert_eq!(
        failed_rules(&run.output),
        ["P2:PowerLinkCompatibility"],
        "{}",
        run.output
    );
    let rows = failed_rows(&run.output);
    // The cord of each rack: two rows, one form. A rack is a transparent container with no
    // export of its own, so it adds no row of its own for the PDU input.
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(
        rows.iter()
            .all(|(_, m)| !m.starts_with("power link SITE/hall/row/racks[0]/rack/ac:")),
        "{rows:?}"
    );
    let cord = rows
        .iter()
        .find(|(_, m)| m.starts_with("power link SITE/hall/feeds[0]/ups_to_pdu:"))
        .unwrap();
    assert!(
        cord.1.contains(
            "source SITE/ups/out0 delivers 200000-240000 mV but load \
             SITE/hall/row/racks[0]/rack/pdu/feed accepts only 100000-120000 mV"
        ),
        "{cord:?}"
    );
    assert!(
        rows.iter().all(|(_, m)| template(m) == template(&cord.1)),
        "{rows:?}"
    );
    // The same form as A4's PSU into a board (which adds the wrapper note).
    let a4 = failed_rows_of_case("A4");
    assert_eq!(
        template(&without_note(&a4[0].1, "(exported as ")),
        template(&cord.1)
    );
}

/// The reference with `edits` (file, find, replace) applied, validated; the run and its scratch
/// directory. A variant of the reference that is not one of the cases A1-A14.
fn validate_reference_with(edits: &[(&str, &str, &str)]) -> (Run, tempfile::TempDir) {
    let manifest = manifest();
    let mut case = manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| text(c, "id") == "A1")
        .unwrap()
        .clone();
    case["variant"]["edits"] = edits
        .iter()
        .map(|(file, find, replace)| {
            serde_json::json!({"file": file, "find": find, "replace": replace})
        })
        .collect();
    case["commands"] = serde_json::json!([["validate", "{design}"]]);
    let dir = tempfile::tempdir().unwrap();
    let design = materialize(&case, dir.path());
    let mut runs = run_commands(&case, &design, dir.path());
    (runs.remove(0), dir)
}

/// The `Error:` line of a failed run.
fn error_line(run: &Run) -> String {
    assert_eq!(run.exit, 1, "{}", run.output);
    run.output
        .lines()
        .find_map(|line| line.strip_prefix("Error: "))
        .unwrap_or_else(|| panic!("no error line: {}", run.output))
        .to_string()
}

/// The header `Hdr2` and its footprint `Pad2` list each other as mates and agree on what each
/// contact carries.
const PAD_GOOD: &str = r#"{"id": "Pad2", "kind": "electrical", "positions": 2, "mates_with": ["Hdr2"], "contacts": [{"position": 0, "function": "tx_p"}, {"position": 1, "function": "tx_n"}]}"#;
/// The footprint with its two contacts swapped: the wrong pin function.
const PAD_SWAPPED: &str = r#"{"id": "Pad2", "kind": "electrical", "positions": 2, "mates_with": ["Hdr2"], "contacts": [{"position": 0, "function": "tx_n"}, {"position": 1, "function": "tx_p"}]}"#;
/// The footprint with no contact table.
const PAD_BARE: &str =
    r#"{"id": "Pad2", "kind": "electrical", "positions": 2, "mates_with": ["Hdr2"]}"#;

/// The reference with one board trace, `tx_to_cap`, given a header at its capacitor end, against
/// the capacitor's pads (a footprint): the board-scale form of a plug against a receptacle
/// (RT-ARCH-799, finding 3). `footprint` is the connector the pads declare and `pad` the catalog
/// entry of `Pad2`. The run is `validate`.
fn validate_header(footprint: &str, pad: &str) -> (Run, tempfile::TempDir) {
    let header = r#""connectors": [{"id": "Smd0402""#;
    let catalog = format!(
        r#""connectors": [{{"id": "Hdr2", "kind": "electrical", "positions": 2, "mates_with": ["Pad2"], "contacts": [{{"position": 0, "function": "tx_p"}}, {{"position": 1, "function": "tx_n"}}]}}, {pad}, {{"id": "Smd0402""#
    );
    let components = r#""components": [

  ]"#;
    let trace = r#""components": [
    {
      "id": "site-to-die.trace-header.v1",
      "revision": "1",
      "kind": "internal_link",
      "source": {"title": "Configured illustrative part for the site-to-die reference design; not a vendor fact", "reference": "examples/designs/site-to-die/README.md", "revision": "1"},
      "interfaces": {
        "a": {"direction": "inout", "granularity": "pin", "binding": {"kind": "fixed", "terminals": ["a"]}, "required": true},
        "b": {"direction": "inout", "granularity": "pin", "binding": {"kind": "fixed", "terminals": ["b"]}, "required": true}
      },
      "terminals": [
        {"id": "a", "modes": ["eth1g"]},
        {"id": "b", "modes": ["eth1g"], "connector": "Hdr2"}
      ],
      "modes": [
        {"id": "eth1g", "protocol": "ethernet", "rate_bps": {"literal": 1000000000}, "lanes": {"literal": 1}}
      ],
      "facts": {"length": {"value": {"literal": 25}, "unit": "millimeters"}},
      "internal_link": {"protocol": "ethernet", "mode": "eth1g", "topology": "point_to_point", "bidirectional": true}
    }
  ]"#;
    let module = "(* blackbox, rt_spec = \"site-to-die.trace-header.v1\" *)\n\
                  module st_trace_header(inout wire a, b); endmodule\n// ---- Devices ----";
    let pads: Vec<(String, String)> = ["f0", "f1", "b0", "b1"]
        .iter()
        .map(|pin| {
            (
                format!(r#"{{"id": "{pin}", "modes": ["eth1g"], "connector": "Smd0402"}}"#),
                format!(r#"{{"id": "{pin}", "modes": ["eth1g"], "connector": "{footprint}"}}"#),
            )
        })
        .collect();
    let mut edits = vec![
        ("connectors.json", header, catalog.as_str()),
        ("connectors.json", components, trace),
        ("design.v", "// ---- Devices ----", module),
        (
            "design.v",
            "st_trace_signal tx_to_cap(.a(ball_tx), .b(cap_chip[0]));",
            "st_trace_header tx_to_cap(.a(ball_tx), .b(cap_chip[0]));",
        ),
    ];
    edits.extend(
        pads.iter()
            .map(|(find, replace)| ("site-and-network.json", find.as_str(), replace.as_str())),
    );
    validate_reference_with(&edits)
}

/// The receptacle with no contact table.
const BARE_RECEPTACLE: (&str, &str, &str) = (
    "connectors.json",
    r#"{"id": "UsbC4Receptacle", "kind": "electrical", "positions": 4, "mates_with": ["UsbC4Plug"], "contacts": [{"position": 0, "function": "vbus"}, {"position": 1, "function": "d_minus"}, {"position": 2, "function": "d_plus"}, {"position": 3, "function": "ground"}]}"#,
    r#"{"id": "UsbC4Receptacle", "kind": "electrical", "positions": 4, "mates_with": ["UsbC4Plug"]}"#,
);

/// The first row of the one failed rule of a run, and its message: `MK7:ConnectorMating`.
fn mating_message(run: &Run) -> String {
    assert_eq!(run.exit, 1, "{}", run.output);
    assert_eq!(
        failed_rules(&run.output),
        ["MK7:ConnectorMating"],
        "{}",
        run.output
    );
    failed_rows(&run.output)[0].1.clone()
}

/// The mating message of case `id`.
fn case_mating_message(id: &str) -> String {
    let rows = failed_rows_of_case(id);
    assert!(
        rows.iter().all(|(rule, _)| rule == "MK7:ConnectorMating"),
        "{id}: {rows:?}"
    );
    rows[0].1.clone()
}

/// The mating test runs at both ends of every link (RT-ARCH-799, finding 3): a header on a board
/// trace against a footprint is checked as a cable end against a face is, by one rule.
#[test]
fn a_header_that_mates_its_footprint_validates_and_one_that_does_not_fails_like_a_cable_end() {
    // The control: the plug mates its receptacle at board scale, so the variant has one fault.
    let (run, _dir) = validate_header("Pad2", PAD_GOOD);
    assert_eq!(run.exit, 0, "{}", run.output);
    assert!(
        run.output.contains("MK7:ConnectorMating") && run.output.contains("PASS"),
        "the mating rule assessed the header and says so: {}",
        run.output
    );

    // Wrong pin function: the contact is named, as at a cable end.
    let (run, _dir) = validate_header("Pad2", PAD_SWAPPED);
    let contact = mating_message(&run);
    assert!(
        contact.contains("face connector Pad2 does not mate conductor"),
        "{contact}"
    );
    assert!(
        contact.contains(
            "tx_to_cap end b connector Hdr2 (contact 0 is tx_n on Pad2 but tx_p on Hdr2)"
        ),
        "{contact}"
    );
    // The one fault at two scales: the cable-scale fibers of A7 and the cable-scale USB of A8.
    let fiber = case_mating_message("A7");
    let note = "(contact ";
    assert_eq!(
        template(&fiber),
        template(&without_note(&contact, note)),
        "{fiber}\n{contact}"
    );
    assert_eq!(
        template(&without_note(&case_mating_message("A8"), note)),
        template(&without_note(&contact, note))
    );

    // Unlike connectors that do not list each other fail with no contact named.
    let (run, _dir) = validate_header("Smd0402", PAD_GOOD);
    let unlike = mating_message(&run);
    assert!(
        unlike.contains("face connector Smd0402 does not mate conductor"),
        "{unlike}"
    );
    assert!(!unlike.contains("(contact"), "{unlike}");
    assert_eq!(template(&fiber), template(&unlike));
}

/// An entry that lists the other as its mate but has no contact table is not compared, and the
/// pair is refused saying so, at a cable end and at a board trace alike; neither is silently
/// accepted (RT-ARCH-799, finding 3).
#[test]
fn a_listed_pair_with_one_contact_table_is_refused_at_both_scales() {
    let (run, _dir) = validate_header("Pad2", PAD_BARE);
    let board = mating_message(&run);
    assert!(
        board.contains("(contact table missing: Hdr2 describes its contacts but Pad2 describes none, so they cannot be compared)"),
        "{board}"
    );
    // The cable end of a node's USB port against the cable's plug.
    let (run, _dir) = validate_reference_with(&[BARE_RECEPTACLE]);
    let cable = mating_message(&run);
    assert!(
        cable.contains("contact table missing: UsbC4Plug describes its contacts but UsbC4Receptacle describes none"),
        "{cable}"
    );
    assert_eq!(
        template(&without_note(&board, "(contact ")),
        template(&without_note(&cable, "(contact ")),
        "{board}\n{cable}"
    );
}

/// A plug and a receptacle that list each other as mates but disagree on what a contact carries
/// fail the mating rule an unlike pair of fiber connectors fails (RT-ARCH-740, RT-ARCH-799): one
/// rule at every scale, with the contact named.
#[test]
fn a_contact_function_disagreement_fails_as_unlike_connectors_do() {
    let fiber = case_mating_message("A7");
    let contact = case_mating_message("A8");
    assert!(
        contact.contains("face connector UsbC4Receptacle does not mate conductor"),
        "{contact}"
    );
    assert!(
        contact.contains("(contact 1 is d_plus on UsbC4Receptacle but d_minus on UsbC4Plug)"),
        "{contact}"
    );
    let note = "(contact ";
    assert_eq!(
        template(&fiber),
        template(&without_note(&contact, note)),
        "{fiber}\n{contact}"
    );
    // The same fault at board scale: a header against a footprint with the wrong pin function.
    // A7 (fibers) and A8 (a USB cable end) are two faults at one scale; this is the second scale.
    let (run, _dir) = validate_header("Pad2", PAD_SWAPPED);
    let board = mating_message(&run);
    assert!(board.contains("(contact 0 is tx_n on Pad2"), "{board}");
    assert_eq!(
        template(&fiber),
        template(&without_note(&board, note)),
        "{fiber}\n{board}"
    );
    assert_eq!(
        template(&without_note(&contact, note)),
        template(&without_note(&board, note)),
        "{contact}\n{board}"
    );
}

/// `validate` says whether a package's pins were compared with a vendor pin table: with the
/// table named in the manifest it states the comparison (a disagreement fails the design, case
/// A11); without it, it states that the pins were not compared (RT-ARCH-799 work 5).
#[test]
fn validate_states_whether_the_package_pins_were_compared() {
    let validate = |drop_table: bool| -> String {
        let dir = tempfile::tempdir().unwrap();
        copy_tree(&example(), dir.path());
        let manifest_path = dir.path().join("design.json");
        if drop_table {
            let mut manifest: Value =
                serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
            manifest
                .as_object_mut()
                .unwrap()
                .remove("vendor_pin_tables")
                .expect("the reference names a vendor pin table");
            fs::write(&manifest_path, manifest.to_string()).unwrap();
        }
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("validate")
            .arg(&manifest_path)
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.status.code(), Some(0), "{text}");
        text
    };
    let compared = validate(false);
    assert!(
        compared.contains(
            "Pin table: site-to-die.package.v1: 9 pins compared with vendor/st-package-pins.csv"
        ),
        "{compared}"
    );
    assert!(!compared.contains("not compared"), "{compared}");
    let uncompared = validate(true);
    assert!(
        uncompared.contains(
            "Pin table: site-to-die.package.v1: 9 pins not compared (the manifest names no \
             vendor_pin_tables entry for it)"
        ),
        "{uncompared}"
    );
}

// ---------------------------------------------------------------------------------------------
// RT-ARCH-803: the materialized view serves a cable that ends on a terminal of any part.
//
// The reference design's cords end on a utility feed, a UPS, a PDU and a computer's power inlet,
// none of them a device port. Every reader of the materialized view serves them: the `target`
// queries (and the MCP server, which shares them), the cable schedule and BOM, the viewer loader
// and the independent trust re-derivation. Expected values are computed from the built design.
// ---------------------------------------------------------------------------------------------

/// A built copy of the reference: its graph directory, and its persisted model.
fn built_reference() -> (tempfile::TempDir, PathBuf, Value) {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("reference.graph");
    let source = dir.path().join("source");
    copy_tree(&example(), &source);
    let design = source.join("design.json");
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(&design)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (anchored_seal, _) = crate::common::verified_model(&graph);
    crate::common::assert_source_anchor_rebuilds(&design, &anchored_seal);
    fs::remove_dir_all(source).unwrap();
    let model = persisted_fabric(&graph);
    (dir, graph, model)
}

/// One cable of the design that ends on a terminal: its identity and both ends, each as the
/// bound path of the connector and, for a terminal, the internal port that names it.
struct Cord {
    id: String,
    ends: [(String, Option<Value>); 2],
}

/// The terminals of the design by vertex path, each as the internal port `{owner_path,
/// component_id, port}` that names it, and the cords that end on one, read from the persisted
/// model with no product function.
fn terminals_and_cords(model: &Value) -> (BTreeMap<String, Value>, Vec<Cord>) {
    let mut terminals = BTreeMap::new();
    for instance in model["internal_topology"]["instances"].as_array().unwrap() {
        let owner = instance["owner_path"].as_str().unwrap();
        for end in instance["fabric_terminals"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let (component, port) = (
                end["component"].as_str().unwrap(),
                end["port"].as_str().unwrap(),
            );
            terminals.insert(
                format!("{owner}/{component}/{port}"),
                json!({"kind": "internal_port", "owner_path": owner,
                       "component_id": component, "port": port}),
            );
        }
    }
    let mut by_cable: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for connector in model["connectors"].as_array().unwrap() {
        if let Some(key) = connector["mate_key"].as_str() {
            by_cable.entry(key.to_string()).or_default().push(connector);
        }
    }
    let mut cords = Vec::new();
    for pair in by_cable.values() {
        assert_eq!(pair.len(), 2);
        let end = |c: &Value| {
            let path = c["bind_port"].as_str().unwrap_or_default().to_string();
            let terminal = terminals.get(&path).cloned();
            (path, terminal)
        };
        let ends = [end(pair[0]), end(pair[1])];
        if ends.iter().any(|(_, terminal)| terminal.is_some()) {
            cords.push(Cord {
                id: pair[0]["authored_cable_id"].as_str().unwrap().to_string(),
                ends,
            });
        }
    }
    (terminals, cords)
}

fn target(graph: &Path, args: &[&str]) -> std::process::Output {
    saved_cli()
        .arg("target")
        .args(args)
        .arg(graph)
        .output()
        .unwrap()
}

/// Every `target` reader serves the reference, and a `connections` query of each cord names each
/// terminal end as the internal port the design lists for it.
#[test]
fn the_target_queries_serve_the_reference_and_name_each_cord_end() {
    let (_dir, graph, model) = built_reference();
    let (terminals, cords) = terminals_and_cords(&model);
    assert!(
        cords.len() >= 10 && terminals.len() >= 10,
        "the reference has cords that end on parts: {} cords, {} terminals",
        cords.len(),
        terminals.len()
    );
    for command in ["describe", "brief", "guide"] {
        let output = target(&graph, &[command, "--json"]);
        assert!(
            output.status.success(),
            "target {command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let list = saved_cli()
        .args([
            "target",
            "query",
            "--operation",
            "list",
            "--json",
            "--arguments",
        ])
        .arg(json!({"kinds": ["cable"]}).to_string())
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        list.status.success(),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    let list: Value = serde_json::from_slice(&list.stdout).unwrap();
    let listed: Vec<&str> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["entity"]["id"].as_str().unwrap())
        .collect();
    for cord in &cords {
        assert!(listed.contains(&cord.id.as_str()), "{} is listed", cord.id);
        let output = saved_cli()
            .args([
                "target",
                "query",
                "--operation",
                "connections",
                "--json",
                "--arguments",
            ])
            .arg(
                json!({"entity": {"kind": "cable", "id": cord.id}, "direction": "both"})
                    .to_string(),
            )
            .arg(&graph)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}: {}",
            cord.id,
            String::from_utf8_lossy(&output.stderr)
        );
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        let relation = reply["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["kind"] == "physical_cable" && item["id"] == cord.id.as_str())
            .unwrap_or_else(|| panic!("{} has a physical_cable relation: {reply}", cord.id));
        let mut named: Vec<&Value> = ["connector_a", "connector_b"]
            .iter()
            .map(|end| &relation[*end]["port"])
            .filter(|port| port["kind"] == "internal_port")
            .collect();
        let mut expected: Vec<&Value> = cord.ends.iter().filter_map(|(_, t)| t.as_ref()).collect();
        named.sort_by_key(|v| v.to_string());
        expected.sort_by_key(|v| v.to_string());
        assert_eq!(named, expected, "{}", cord.id);
    }
}

/// The cable schedule and BOM list every cord, each end located by the rule: the device or part
/// that owns it, and the rack that carries that owner (the owner itself when it is a rack).
#[test]
fn the_cable_schedule_and_bom_list_the_cords_with_their_end_locations() {
    let (dir, graph, model) = built_reference();
    let (terminals, cords) = terminals_and_cords(&model);
    let workspace = dir.path().join("workspace");
    let artifacts = dir.path().join("artifacts");
    for args in [
        vec![
            "design".into(),
            graph.display().to_string(),
            "--workspace".into(),
            workspace.display().to_string(),
        ],
        vec![
            "artifacts".into(),
            "--workspace".into(),
            workspace.display().to_string(),
            "--output".into(),
            artifacts.display().to_string(),
            "--cable-schedule".into(),
            "--bom".into(),
            "--labels".into(),
        ],
    ] {
        let output = saved_cli().args(&args).output().unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    let mut rows = schedule.lines();
    let header: Vec<&str> = rows.next().unwrap().split(',').collect();
    let column = |name: &str| header.iter().position(|h| *h == name).unwrap();
    let rows: Vec<Vec<&str>> = rows.map(|row| row.split(',').collect()).collect();
    let labels = fs::read_to_string(artifacts.join("cable_labels.csv")).unwrap();
    let labels: Vec<Vec<&str>> = labels
        .lines()
        .skip(1)
        .map(|line| line.split(',').collect())
        .collect();
    let hierarchy = model["graph_hierarchy"].as_array().unwrap();
    let row = |path: &str| hierarchy.iter().find(|row| row["path"] == path);
    // The owner of a terminal: the hierarchy node of its part, else the instance owner. The rack
    // that carries an owner: itself when a rack, else the nearest rack above it, else none.
    let owner_of = |path: &str| -> String {
        let port = &terminals[path];
        let (owner, component) = (
            port["owner_path"].as_str().unwrap(),
            port["component_id"].as_str().unwrap(),
        );
        let part = format!("{owner}/{component}");
        if row(&part).is_some() {
            part
        } else {
            owner.to_string()
        }
    };
    let rack_of = |owner: &str| -> String {
        let mut at = Some(owner.to_string());
        while let Some(path) = at {
            let Some(node) = row(&path) else { break };
            if node["kind"] == "rack" {
                return path;
            }
            at = node["parent_path"].as_str().map(str::to_string);
        }
        String::new()
    };
    for cord in &cords {
        let row = rows
            .iter()
            .find(|row| row[column("cable_id")] == cord.id)
            .unwrap_or_else(|| panic!("{} is in the cable schedule", cord.id));
        let mut matched = 0;
        for (side, (path, terminal)) in ["a", "b"].iter().zip(&cord.ends) {
            assert_eq!(
                row[column(&format!("{side}_port"))],
                path.as_str(),
                "{}",
                cord.id
            );
            let labels: Vec<_> = labels
                .iter()
                .filter(|label| label[1] == "cable" && label[2] == cord.id && label[3] == *side)
                .collect();
            assert_eq!(labels.len(), 1, "{} end {side} has one label", cord.id);
            let label = labels[0];
            assert!(
                !label[0].is_empty(),
                "{} end {side} has a label code",
                cord.id
            );
            assert_eq!(
                label[4],
                row[column(&format!("{side}_device"))],
                "{}",
                cord.id
            );
            assert_eq!(label[5], path.as_str(), "{}", cord.id);
            assert_eq!(
                label[6],
                row[column(&format!("{side}_rack"))],
                "{}",
                cord.id
            );
            if terminal.is_some() {
                let owner = owner_of(path);
                assert_eq!(row[column(&format!("{side}_device"))], owner, "{}", cord.id);
                let rack = rack_of(&owner);
                let located = row[column(&format!("{side}_rack"))];
                // A device keeps its own placement, which can name its rack as well.
                assert!(
                    located == rack || (located.is_empty() && rack.is_empty()),
                    "{}: {located} vs {rack}",
                    cord.id
                );
                matched += 1;
            }
        }
        assert!(matched > 0);
    }
    // The BOM counts every cable of the design, the cords among them.
    let bom = fs::read_to_string(artifacts.join("bom.csv")).unwrap();
    let cable_rows: usize = bom
        .lines()
        .filter(|line| line.starts_with("cable,"))
        .map(|line| line.rsplit(',').next().unwrap().parse::<usize>().unwrap())
        .sum();
    assert_eq!(
        cable_rows,
        rows.len(),
        "every cable of the schedule is in the BOM"
    );
    assert!(cable_rows >= cords.len());
}

/// The viewer loader accepts the reference and serves its cords: a rack query returns every cord
/// that ends on a part carried by that rack (a PDU in it, a computer's inlet), and the packed
/// readers accept the cords, whose ends have no placement in the scene.
#[test]
fn the_viewer_loads_the_reference_and_serves_its_cords_by_rack() {
    let (_archive, _seal, stored) =
        crate::common::build_physical_archive(&example().join("design.json"));
    let fabric = stored.fabric().unwrap();
    let state = fabric_viewer::state::AppState::from_fabric(fabric.clone())
        .unwrap_or_else(|error| panic!("the viewer loads the reference: {error:#}"));
    state.fabric_cables_json().unwrap();
    state.packed_cables_binary().unwrap();
    state.packed_arrow_ipc_binary().unwrap();
    state
        .logical_topology(fabric_viewer::logical::LogicalQueryLimit::default())
        .unwrap();
    let terminals: std::collections::BTreeMap<String, String> = fabric
        .internal_topology
        .as_ref()
        .unwrap()
        .instances
        .iter()
        .flat_map(|instance| {
            instance.fabric_terminals.iter().map(|end| {
                let part = format!("{}/{}", instance.owner_path, end.component);
                let carried = fabric.graph_hierarchy.iter().any(|row| row.path == part);
                (
                    instance.fabric_terminal_path(end).unwrap(),
                    if carried {
                        part
                    } else {
                        instance.owner_path.clone()
                    },
                )
            })
        })
        .collect();
    // The oracle: the rack that carries a part is the part itself when a rack, else the nearest
    // rack above it, walked over the design's own parent rows.
    let rack_of = |owner: &str| -> Option<String> {
        let mut at = Some(owner.to_string());
        while let Some(path) = at {
            let row = fabric.graph_hierarchy.iter().find(|row| row.path == path)?;
            if row.kind == fabric_model::schema::NodeKind::Rack {
                return Some(path);
            }
            at = row.parent_path.clone();
        }
        None
    };
    let mut checked = 0;
    for rack in &fabric.racks {
        let reply: Value = serde_json::from_str(
            &state
                .cables_for_racks(&std::collections::HashSet::from([rack.id.clone()]))
                .unwrap(),
        )
        .unwrap();
        let served: Vec<&str> = reply["cables"]
            .as_array()
            .unwrap()
            .iter()
            .map(|cable| cable["id"].as_str().unwrap())
            .collect();
        for connector in &fabric.connectors {
            let Some(owner) = connector
                .bind_port
                .as_deref()
                .and_then(|p| terminals.get(p))
            else {
                continue;
            };
            if rack_of(owner).as_deref() == Some(rack.id.as_str()) {
                let id = connector.authored_cable_id.as_deref().unwrap();
                assert!(
                    served.contains(&id),
                    "{id} ends in {} and is served for it",
                    rack.id
                );
                checked += 1;
            }
        }
    }
    assert!(
        checked >= 4,
        "cords end on parts carried by the racks: {checked}"
    );
}

/// The independent trust re-derivation agrees with the materializer on the reference, with the
/// authored cable identities of its cords and with generated ones (cable naming is then the
/// whole of the cords' identity).
#[test]
fn the_trust_rederivation_agrees_with_the_materializer_on_the_reference() {
    let (_archive, _seal, stored) =
        crate::common::build_physical_archive(&example().join("design.json"));
    let fabric = stored.fabric().unwrap();
    for authored in [true, false] {
        let mut fabric = fabric.clone();
        if !authored {
            for connector in &mut fabric.connectors {
                connector.authored_cable_id = None;
            }
            fabric.source_origins = None;
        }
        let view = fabric_engine::materialization::materialize(
            &fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .unwrap_or_else(|error| panic!("authored ids {authored}: {error}"));
        assert!(!view.cables.is_empty());
        let unmet = fabric_trust::validate_materialized(&fabric, &view);
        assert!(unmet.is_empty(), "authored ids {authored}: {unmet:?}");
        if !authored {
            assert!(
                view.cables
                    .iter()
                    .all(|cable| cable.id.starts_with("direct.")),
                "{:?}",
                view.cables.iter().map(|c| &c.id).collect::<Vec<_>>()
            );
        }
    }
}

/// The cord-ends fixture (a two-device design with one cord whose ends differ, RT-ARCH-974) with
/// `edits` (file, find, replace) applied, validated; the run and its scratch directory.
fn validate_cord_ends(edits: &[(&str, &str, &str)]) -> (Run, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/cord-ends"),
        dir.path(),
    );
    for (file, find, replace) in edits {
        let path = dir.path().join(file);
        let source = fs::read_to_string(&path).unwrap();
        assert_eq!(source.matches(find).count(), 1, "{file}: {find:?}");
        fs::write(&path, source.replace(find, replace)).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["validate", dir.path().join("design.json").to_str().unwrap()])
        .output()
        .unwrap();
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    let run = Run {
        exit: output.status.code().expect("the CLI exited by signal"),
        output: text.replace(dir.path().to_str().unwrap(), "<dir>"),
    };
    (run, dir)
}

/// The switch's face of the cord-ends fixture, which meets the cord's end `a` (a plug).
const CORD_ENDS_SWITCH_FACE: &str =
    r#"{"id": "t0", "logical_index": 0, "modes": ["eth1g"], "connector": "UsbReceptacle"}"#;

/// A cord with two different ends mates the faces it meets end by end (RT-ARCH-974): the node
/// cord of the reference design validates with its C13 connector end on the node's C14 inlet, and
/// the same cord with that inlet spelled C13 (a connector end on a connector face) is refused by
/// MK7 with one message that names the cord, the end, both connectors and that they do not mate.
/// The same fault on a two-device design (a plug end on a plug face) fails with the same rule and
/// the same message template: one rule and one template at every scale (RT-ARCH-799).
#[test]
fn a_cord_plugged_the_wrong_way_round_is_refused_by_the_mating_rule_at_every_scale() {
    // The wrong way round: the C13 connector end of a node cord on a C13 face.
    // The edit spells the inlet of the node's PSU C13, and every node has one: a row per node
    // cord (2 racks of 2 nodes), each the one rule and the one message.
    let reference = failed_rows_of_case("A19");
    let node_cords: Vec<String> = (0..2)
        .flat_map(|rack| (0..2).map(move |node| (rack, node)))
        .map(|(rack, node)| format!("SITE/hall/row/racks[{rack}]/rack/nodes[{node}]/node_cord"))
        .collect();
    assert_eq!(reference.len(), node_cords.len(), "{reference:?}");
    for cord in &node_cords {
        let rows: Vec<_> = reference
            .iter()
            .filter(|(_, message)| message.contains(&format!("conductor {cord} end b connector")))
            .collect();
        assert_eq!(rows.len(), 1, "{cord}: {reference:?}");
        assert_eq!(rows[0].0, "MK7:ConnectorMating");
        assert!(
            rows[0]
                .1
                .contains("face connector IecC13 does not mate conductor")
                && rows[0].1.ends_with("end b connector IecC13"),
            "{}",
            rows[0].1
        );
    }
    let message = &reference[0].1;

    // The control: the reference design and the small design, each the right way round.
    let (run, _dir) = validate_reference_with(&[]);
    assert_eq!(run.exit, 0, "{}", run.output);
    let (run, _dir) = validate_cord_ends(&[]);
    assert_eq!(run.exit, 0, "{}", run.output);

    // The small design: the plug end `a` on a plug face.
    let (run, _dir) = validate_cord_ends(&[(
        "parts.json",
        CORD_ENDS_SWITCH_FACE,
        r#"{"id": "t0", "logical_index": 0, "modes": ["eth1g"], "connector": "UsbPlug"}"#,
    )]);
    let small = mating_message(&run);
    assert!(
        small.contains("face connector UsbPlug does not mate conductor")
            && small.contains("c end a connector UsbPlug"),
        "{small}"
    );
    assert_eq!(template(message), template(&small), "{message}\n{small}");
}

// RT-ARCH-799, done-when box 2: `trace`, `simulate --fail` and the `target` query serve a board,
// package or die entity with the same commands and output shapes as a datacenter entity. Each
// test below runs one command on a datacenter entity and on a board entity of the one reference
// design and asserts the one shape; none names a scale in its assertion.

const NODE: &str = "SITE/hall/row/racks[0]/rack/nodes[0]/node";

fn cli(args: &[&str]) -> Run {
    let output = saved_cli().args(args).output().unwrap();
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Run {
        exit: output.status.code().expect("the CLI exited by signal"),
        output: text,
    }
}

/// A datacenter connection (a cable between devices) and a board connection (a trace inside a
/// device): the two-port modules of one design.
fn connections_of_two_scales() -> [String; 2] {
    [
        "SITE/hall/row/rack_to_rack".to_string(),
        format!("{NODE}/board/tx_to_cage"),
    ]
}

#[test]
fn trace_fails_a_cable_or_a_board_trace_by_name_with_one_message() {
    let (_dir, graph, _) = built_reference();
    let graph = graph.to_str().unwrap();
    let from = format!("{NODE}/board/pkg/die/tx");
    let to = "SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/rx";
    let mut shapes = Vec::new();
    for connection in connections_of_two_scales() {
        let run = cli(&[
            "trace",
            graph,
            "--from",
            &from,
            "--to",
            to,
            "--fail-cable",
            &connection,
        ]);
        // The die's one transmit path crosses both, so each failure cuts every path.
        assert_eq!(run.exit, 1, "{}", run.output);
        assert!(run.output.contains("uses a failed cable"), "{}", run.output);
        shapes.push(run.output.replace(&connection, "<connection>"));
    }
    assert_eq!(shapes[0], shapes[1], "{shapes:?}");
}

/// The line labels of a `simulate` report: each line's text up to its first digit or path.
fn report_labels(output: &str) -> Vec<String> {
    output
        .lines()
        .skip(1)
        .map(|line| {
            let end = line
                .find(|c: char| c.is_ascii_digit() || c == '/')
                .unwrap_or(line.len());
            line[..end].trim_end_matches([' ', ':']).trim().to_string()
        })
        .filter(|label| !label.is_empty())
        .collect()
}

#[test]
fn simulate_fail_cable_takes_a_cable_or_a_board_trace_and_reports_one_shape() {
    let (_dir, graph, _) = built_reference();
    let graph = graph.to_str().unwrap();
    let mut shapes = Vec::new();
    for connection in connections_of_two_scales() {
        let run = cli(&["simulate", graph, "--fail-cable", &connection]);
        assert_eq!(run.exit, 0, "{}", run.output);
        assert!(
            run.output
                .starts_with(&format!("Failing cable(s) {connection}:")),
            "{}",
            run.output
        );
        // A connection fails by what it cuts: it is never a failed part, as a device is.
        assert!(!run.output.contains("Failed part:"), "{}", run.output);
        shapes.push(report_labels(&run.output));
    }
    // The same rows, the lost-devices lists aside, which exist only where a device is lost.
    let rows = |labels: &[String]| -> Vec<String> {
        labels
            .iter()
            .filter(|label| !label.contains("device(s)") || label.starts_with("Devices"))
            .cloned()
            .collect()
    };
    assert_eq!(rows(&shapes[0]), rows(&shapes[1]), "{shapes:?}");
}

#[test]
fn simulate_fail_scope_counts_a_cable_and_a_board_trace_as_one_cable() {
    let (_dir, graph, _) = built_reference();
    let graph = graph.to_str().unwrap();
    for connection in connections_of_two_scales() {
        let run = cli(&["simulate", graph, "--fail-scope", &connection]);
        assert_eq!(run.exit, 0, "{}", run.output);
        assert!(
            run.output.starts_with(&format!(
                "Failing scope {connection}: 0 device(s), 0 passive part(s), 1 cable(s)"
            )),
            "{}",
            run.output
        );
    }
}

#[test]
fn target_returns_a_usable_reference_for_an_internal_part_called_a_device() {
    let (_dir, graph, _) = built_reference();
    let graph = graph.to_str().unwrap();
    let path = format!("{NODE}/board/buck");
    let device = json!({"kind": "device", "path": path});
    let args = json!({"entity": device, "direction": "both"}).to_string();
    let wrong = cli(&[
        "target",
        "query",
        graph,
        "--operation",
        "connections",
        "--arguments",
        &args,
        "--json",
    ]);
    assert_ne!(wrong.exit, 0, "{}", wrong.output);
    let error: Value = serde_json::from_str(&wrong.output).unwrap();
    assert_eq!(error["error"]["code"], "ENTITY_NOT_FOUND");
    let message = error["error"]["message"].as_str().unwrap();
    let reference = message
        .lines()
        .find_map(|line| line.strip_prefix("Use entity "))
        .unwrap_or_else(|| panic!("{message}"));
    let entity: Value = serde_json::from_str(reference).unwrap();
    assert_eq!(
        entity,
        json!({"kind":"internal_component","owner_path":NODE,"component_id":"board/buck"})
    );
    let args = json!({"entity": entity, "direction":"both"}).to_string();
    let found = saved_cli()
        .env("RUST_LOG", "info")
        .args([
            "target",
            "query",
            graph,
            "--operation",
            "connections",
            "--arguments",
            &args,
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        found.status.success(),
        "{}",
        String::from_utf8_lossy(&found.stderr)
    );
    let reply: Value = serde_json::from_slice(&found.stdout).unwrap();
    assert!(reply["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == "board/core_supply/attachment/a"));
}

#[test]
fn target_connections_prints_one_line_per_link_with_its_ends_at_every_scale() {
    let (_dir, graph, fabric) = built_reference();
    let cable = "SITE/hall/row/rack_to_rack";
    let want: BTreeMap<_, _> = fabric["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|connector| connector["authored_cable_id"] == cable)
        .map(|connector| {
            (
                connector["id"].as_str().unwrap(),
                connector["bind_port"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(want.len(), 2);
    let arguments = json!({"entity":{"kind":"cable","id":cable}, "direction":"both"}).to_string();
    let output = target(
        &graph,
        &[
            "query",
            "--operation",
            "connections",
            "--json",
            "--arguments",
            &arguments,
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    let physical = reply["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "physical_cable" && item["id"] == cable)
        .unwrap();
    for end in [&physical["connector_a"], &physical["connector_b"]] {
        let path = want[end["id"].as_str().unwrap()];
        let (device, port) = path.rsplit_once('/').unwrap();
        assert_eq!(port, "p2");
        assert_eq!(
            end["port"],
            json!({"kind":"fabric_port", "path":path, "device_path":device, "bank":"ports"})
        );
    }
    let graph = graph.to_str().unwrap();
    // A cable's connections, a board trace's, a die's and a die port's.
    let entities = [
        json!({"kind":"cable","id":cable}),
        json!({"kind":"internal_component","component_id":"board/rx_to_cage","owner_path":NODE}),
        json!({"kind":"internal_component","component_id":"board/pkg/die","owner_path":NODE}),
        json!({"kind":"internal_port","component_id":"board/pkg/die","port":"rx","owner_path":NODE}),
    ];
    for entity in entities {
        let arguments = json!({"entity": entity, "direction": "both"}).to_string();
        let run = cli(&[
            "target",
            "query",
            graph,
            "--operation",
            "connections",
            "--arguments",
            &arguments,
        ]);
        assert_eq!(run.exit, 0, "{}", run.output);
        let mut lines = run.output.lines();
        let header = lines.next().unwrap();
        // The header names the entity, never `?`.
        assert!(
            header.starts_with("SITE/") && header.contains(" connection(s)"),
            "{header}"
        );
        let relations: Vec<&str> = lines
            .take_while(|line| line.starts_with("  "))
            .map(str::trim)
            .collect();
        assert!(!relations.is_empty(), "{}", run.output);
        // A conductor is one line, as a cable is, with its own id.
        if entity["component_id"] == "board/rx_to_cage" {
            assert_eq!(relations.len(), 1, "{}", run.output);
            assert!(
                relations[0].ends_with("  [board/rx_to_cage]"),
                "{relations:?}"
            );
        }
        // Each relation reads `kind  A <-> B  medium  [id]`: both ends and the medium.
        for line in relations {
            assert!(
                (line.contains(" <-> ") && line.contains("  [") && line.contains(']'))
                    || line.starts_with("binding"),
                "{line}"
            );
        }
    }
}

#[test]
fn trace_prints_the_length_of_a_path_without_cables_in_metres_like_any_path() {
    let (_dir, graph, _) = built_reference();
    let graph = graph.to_str().unwrap();
    let from = format!("{NODE}/board/pkg/die/tx");
    let to = format!("{NODE}/board/cage/host_rx");
    let board = cli(&["trace", graph, "--from", &from, "--to", &to]);
    assert_eq!(board.exit, 0, "{}", board.output);
    let nic = format!("{NODE}/nic");
    let far = "SITE/hall/row/racks[1]/rack/nodes[0]/node/nic";
    let rack = cli(&["trace", graph, "--from", &nic, "--to", far]);
    assert_eq!(rack.exit, 0, "{}", rack.output);
    let unit = |run: &Run| -> String {
        let line = run
            .output
            .lines()
            .find(|line| line.starts_with("  Cable length: "))
            .unwrap_or_else(|| panic!("{}", run.output));
        line.rsplit(' ').next().unwrap().to_string()
    };
    assert_eq!(
        unit(&board),
        unit(&rack),
        "{}\n{}",
        board.output,
        rack.output
    );
}

/// Compare every row, including ordered physical witnesses, across the two producers.
fn assert_conductor_rows(design: &Path, expected_failure: Option<&str>) {
    let project = fabric_verilog::project::Project::load(design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut frontend = fabric_verilog::elaborate::Elaborator::default();
    frontend.omit_index_copies = true;
    let mut blocks = frontend
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    blocks.order_term_cells().unwrap();
    let authored = fabric_engine::build::scoped::evaluate(&project, &blocks).unwrap();
    let cx = fabric_engine::build::BuildCx::for_compilation(&blocks, &registry)
        .unwrap()
        .with_scoped(&authored);
    let mut lowered = fabric_engine::build::term_lower(&cx).unwrap();
    lowered.root_facts = fabric_engine::build::expand::root_facts(&cx).unwrap();
    let mut stored = fabric_engine::model_store::StoredModel::new(lowered).unwrap();
    stored.sources = blocks
        .evidence
        .inputs
        .iter()
        .map(|input| fabric_engine::model_store::SourceArtifact {
            path: input.path.to_string_lossy().into_owned(),
            sha256: input.sha256.clone(),
            kind: "source".into(),
        })
        .collect();
    let fabric = stored.fabric().unwrap();
    let expected = fabric_verify::conductor_checks::conductor_checks(&fabric);
    let failures: Vec<_> = expected.iter().filter(|row| !row.passed).collect();
    match expected_failure {
        Some(rule) => {
            assert!(
                !failures.is_empty(),
                "the independent fixture must fail {rule}"
            );
            assert!(failures.iter().all(|row| row.check_name() == rule));
        }
        None => assert!(failures.is_empty()),
    }
    let scratch = tempfile::tempdir().unwrap();
    let report = match fabric_engine::model_store::physical::build_archive(
        design,
        scratch.path(),
        Default::default(),
        false,
    ) {
        Ok(built) => built.checks.report,
        Err(error) => {
            error
                .downcast::<fabric_engine::model_store::physical::FailedChecks>()
                .unwrap()
                .checks
                .report
        }
    };
    let conductor_names: std::collections::BTreeSet<&str> =
        expected.iter().map(|row| row.check_name()).collect();
    let actual: Vec<_> = report
        .checks()
        .iter()
        .filter(|row| conductor_names.contains(row.check_name()))
        .collect();
    assert_eq!(
        json!(actual),
        json!(expected),
        "all conductor rows must match for {expected_failure:?}"
    );
}

#[test]
fn conductor_checks_per_term_equal_flat() {
    let cases = manifest();
    for (id, fault) in [
        ("A1", None),
        ("A2", Some("P1:DownstreamPowerBudget")),
        ("A3", Some("P1:DownstreamPowerBudget")),
        ("A4", Some("P2:PowerLinkCompatibility")),
        ("A5", Some("P2:PowerLinkCompatibility")),
        ("A7", Some("MK7:ConnectorMating")),
        ("A8", Some("MK7:ConnectorMating")),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let case = cases["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["id"] == id)
            .unwrap();
        let design = materialize(case, dir.path());
        assert_conductor_rows(&design, fault);
    }
}

/// Exercise the board and power checks at the public build and saved-model boundaries.
#[test]
fn boards_power_path_never_flattens() {
    const DESIGNS: [&str; 5] = [
        "board-pads",
        "site-to-die",
        "site-to-die-fursoy",
        "xiao-uart-cluster",
        "nanodc-mixed-media",
    ];
    let source = tempfile::tempdir().unwrap();
    let models = tempfile::tempdir().unwrap();
    let run = |command: &mut Command| {
        let output = command.env("COMPUTWIN_STAGE_TIMING", "1").output().unwrap();
        let stages = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{command:?}: {stages}");
        for boundary in [
            "flat_hdl_expand",
            "flat_fabric_construct",
            "flat_fabric_expand_full",
            "flat_fabric_expand_stored",
            "flat_fabric_view",
            "flat_model_list_placements",
        ] {
            assert!(
                !stages.contains(boundary),
                "{command:?}: {boundary}\n{stages}"
            );
        }
        output
    };

    for name in DESIGNS {
        let project = source.path().join(name);
        copy_tree(&example().with_file_name(name), &project);
        let path = project.join("design.json");

        let output = run(Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("build")
            .arg(&path)
            .arg("-o")
            .arg(models.path().join(name)));
        assert!(String::from_utf8_lossy(&output.stderr).contains("stage_timing publish "));
    }
    source.close().unwrap();
    for name in DESIGNS {
        let graph = models.path().join(name);
        let read = |path: &Path, operation: &str| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
            command
                .env("COMPUTWIN_YOSYS", "/no-authoring-tool")
                .arg(operation)
                .arg(path);
            if operation == "validate" {
                command.args(["--format", "json"]);
            }
            let mut doc: Value = serde_json::from_slice(&run(&mut command).stdout).unwrap();
            if operation == "validate" {
                doc.as_object_mut().unwrap().remove("duration_ms");
                assert_eq!(doc["passed"], true, "{name}");
            } else {
                assert!(doc.get("expansion_budget").is_none(), "{name}");
                assert!(doc["instances"].as_u64().unwrap() > 1, "{name}");
            }
            doc
        };
        for operation in ["inspect", "validate"] {
            assert_eq!(
                read(&graph, operation),
                read(&graph.join("model.sqlite"), operation),
                "{name} {operation}"
            );
        }
    }
}

#[test]
fn separate_rack_domains_report_the_shared_physical_component() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    copy_tree(&example(), &source);
    let tcl = source.join("constraints.tcl");
    let mut text = fs::read_to_string(&tcl).unwrap();
    let start = text.find("create_network_domain data").unwrap();
    let end = text.find("# Recovery:").unwrap();
    text.replace_range(
        start..end,
        r#"
current_block st_rack {
    create_network_domain data
    set pins {}
    for {set n 0} {$n < 2} {incr n} {
        lappend pins {*}[get_pins [format {nodes[%d]/node/nic} $n]]
    }
    set_property RT_REACHABILITY_TERMINALS $pins [get_domains data]
}
"#,
    );
    fs::write(tcl, text).unwrap();
    let manifest = source.join("design.json");
    let original_manifest = fs::read(&manifest).unwrap();
    for budget_one in [false, true] {
        if budget_one {}
        for verb in ["validate", "build"] {
            let out = root.path().join("out");
            let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
            command.arg(verb).arg(&manifest);
            if verb == "build" {
                command.arg("-o").arg(&out);
            }
            let result = command.output().unwrap();
            assert!(!result.status.success());
            assert!(!out.join("model.sqlite").exists());
            let report = format!(
                "{}{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(
                report
                    .lines()
                    .any(|line| line.starts_with("Error: [graph.no_partitions]"))
                    && report.contains("short between declared reachability domains"),
                "{report}"
            );
            assert!(
                report.contains("one connected component of 108 vertices"),
                "{report}"
            );
            for rack in 0..2 {
                let witness = format!("SITE%2Fhall%2Frow%2Fracks%5B{rack}%5D%2Frack%3Adata at SITE/hall/row/racks[{rack}]/rack/nodes[0]/node/nic");
                assert!(report.contains(&witness), "{report}");
            }
        }
    }
    let joined = r#"
current_block st_row {
    create_network_domain data
    set pieces {}
    for {set r 0} {$r < 2} {incr r} {
        lappend pieces {*}[get_domains [format {racks[%d]/rack:data} $r]]
    }
    set_property RT_REACHABILITY_TERMINALS $pieces [get_domains data]
}
"#;
    let tcl = source.join("constraints.tcl");
    let joined = format!("{}\n{joined}", fs::read_to_string(&tcl).unwrap());
    fs::write(&tcl, joined).unwrap();
    for budget in ["one", "stock"] {
        if budget == "stock" {
            fs::write(&manifest, &original_manifest).unwrap();
        }
        for verb in ["validate", "build"] {
            let out = root.path().join(budget);
            let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
            command.arg(verb).arg(&manifest);
            if verb == "build" {
                command.arg("-o").arg(&out);
            }
            let result = command.output().unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            if verb == "build" {
                assert!(out.join("model.sqlite").is_file());
            }
        }
    }
}

#[test]
fn repeated_board_power_findings_bind_checked_source_and_detached_models() {
    use fabric_engine::model_store;

    let cases = manifest();
    // A13 keeps an authored unknown route length. The last case removes a fact
    // needed to certify the electrical budget, so checked publication must fail.
    for (id, unknown_power) in [("A1", false), ("A3", false), ("A13", false), ("A1", true)] {
        let source = tempfile::tempdir().unwrap();
        let path = materialize(
            cases["cases"]
                .as_array()
                .unwrap()
                .iter()
                .find(|case| case["id"] == id)
                .unwrap(),
            source.path(),
        );
        if unknown_power {
            let facts = source.path().join("package.json");
            let doc = fs::read_to_string(&facts).unwrap();
            let known = r#""literal": 13500"#;
            assert_eq!(doc.matches(known).count(), 1);
            fs::write(
                facts,
                doc.replace(known, r#""unknown": "configured die draw unavailable""#),
            )
            .unwrap();
        }

        let valid = id != "A3" && !unknown_power;
        let stage = tempfile::tempdir().unwrap();
        let independent = match model_store::physical::build_archive(
            &path,
            stage.path(),
            Default::default(),
            false,
        ) {
            Ok(built) => {
                assert!(valid);
                built.checks.report
            }
            Err(error) => {
                assert!(!valid);
                error
                    .downcast::<model_store::physical::FailedChecks>()
                    .unwrap()
                    .checks
                    .report
            }
        };
        assert_eq!(independent.passed(), valid);
        let checks = json!(independent.checks());
        let power: Vec<_> = checks
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["check_name"] == "P1:DownstreamPowerBudget")
            .collect();
        let first = "SITE/hall/row/racks[0]/rack/nodes[0]/node/board";
        if id == "A3" {
            assert_eq!(power.len(), 4, "two racks with two boards each");
            assert_eq!(power[0]["details"]["subject"], format!("{first}/buck/vout"));
            assert_eq!(
                power[0]["details"]["loads"],
                json!([format!("{first}/pkg/die")])
            );
            // 13,500 mW at the 855 mV lower limit, rounded up to whole mA.
            let current = 13_500_000_u64.div_ceil(855);
            let words = format!("draws {current} mA at 855 mV, over its 1000 mA limit");
            assert!(power
                .iter()
                .all(|row| row["message"].as_str().unwrap().ends_with(&words)));
        } else if unknown_power {
            assert_eq!(power.len(), 32, "eight assessed subjects per board");
            assert_eq!(power[0]["details"]["subject"], format!("{first}/p12v"));
            assert_eq!(
                power[0]["message"],
                format!("unknown power fact at {first}/pkg/die; fix its specification")
            );
        } else {
            assert_eq!(power.len(), 1);
            assert_eq!(power[0]["passed"], true);
        }
        let source_report = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("validate")
            .arg(&path)
            .args(["--require-checked", "--format", "json"])
            .output()
            .unwrap();
        assert_eq!(source_report.status.success(), valid, "{:?}", source_report);
        let report: Value = serde_json::from_slice(&source_report.stdout).unwrap();
        assert_eq!(
            report["checks"], checks,
            "{id}, unknown power: {unknown_power}"
        );
        if valid {
            assert_eq!(report["authority"]["evidence_level"], "checked");
        }

        let out = tempfile::tempdir().unwrap();
        let archive = out.path().join("site.graph");
        let build = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("build")
            .arg(&path)
            .args(["--require-checked", "-o"])
            .arg(&archive)
            .output()
            .unwrap();
        assert_eq!(build.status.success(), valid, "{:?}", build);
        let sqlite = archive.join(model_store::MODEL_FILE);
        if !valid {
            assert!(!sqlite.exists() && !archive.join(model_store::SEAL_FILE).exists());
            continue;
        }
        let (seal, _) = crate::common::verified_model(&archive);
        assert!(seal.graph.is_none());
        source.close().unwrap();
        for input in [&archive, &sqlite] {
            let saved = saved_cli()
                .arg("validate")
                .arg(input)
                .args(["--require-checked", "--format", "json"])
                .output()
                .unwrap();
            assert!(saved.status.success(), "{:?}", saved);
            let doc: Value = serde_json::from_slice(&saved.stdout).unwrap();
            assert_eq!(doc["authority"]["evidence_level"], "checked");
            assert_eq!(doc["checks"], checks);
            let trace = saved_cli()
                .arg("trace")
                .arg(input)
                .args([
                    "--from",
                    "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/tx",
                    "--to",
                    "SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/rx",
                ])
                .output()
                .unwrap();
            assert!(trace.status.success(), "{:?}", trace);
            let trace = String::from_utf8(trace.stdout).unwrap();
            let expected = if id == "A13" {
                "length=unknown (routed length not measured)"
            } else {
                "length=25 mm"
            };
            assert!(
                trace.lines().any(|line| {
                    line.contains("conductor=racks[0]/rack/nodes[0]/node/board/tx_to_cap ")
                        && line.ends_with(expected)
                }),
                "{trace}"
            );
        }
    }

    // A bound package pin cannot change the direction of the physical die.
    let source = tempfile::tempdir().unwrap();
    let a10 = cases["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == "A10")
        .unwrap();
    let path = materialize(a10, source.path());
    let stage = tempfile::tempdir().unwrap();
    let failure =
        model_store::physical::build_archive(&path, stage.path(), Default::default(), false)
            .err()
            .expect("pin direction mismatch must fail");
    let reason = "interface `tx`: direction differs, specification direction input, HDL port direction output";
    assert!(format!("{failure:#}").ends_with(reason), "{failure:#}");
    let out = tempfile::tempdir().unwrap();
    let archive = out.path().join("pin-mismatch.graph");
    let build = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(&path)
        .args(["--require-checked", "-o"])
        .arg(&archive)
        .output()
        .unwrap();
    assert!(!build.status.success());
    assert!(
        String::from_utf8_lossy(&build.stderr).contains(reason),
        "{build:?}"
    );
    assert!(!archive.join(model_store::MODEL_FILE).exists());
    assert!(!archive.join(model_store::SEAL_FILE).exists());
}

#[test]
fn a_mixed_mode_package_export_only_projects_real_power_wiring() {
    use fabric_engine::model_store;
    use fabric_model::conductors::TerminalRef;

    let source = tempfile::tempdir().unwrap();
    copy_tree(&example(), source.path());
    let spec = source.path().join("package.json");
    let mut body: Value = serde_json::from_slice(&fs::read(&spec).unwrap()).unwrap();
    let package = &mut body["components"][0];
    assert_eq!(package["id"], "site-to-die.package.v1");
    let signal = package["terminals"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|terminal| terminal["id"] == "C1")
        .unwrap();
    assert_eq!(signal["modes"], json!(["jtag"]));
    assert_eq!(signal["export"]["interface"], "tck");
    signal["modes"] = json!(["jtag", "core_rail_in"]);

    let manifest = source.path().join("design.json");
    fs::write(&spec, body.to_string()).unwrap();
    // A genuinely incompatible physical export is still rejected before the
    // electrical projection sees it.
    let stage = tempfile::tempdir().unwrap();
    let term_error =
        model_store::physical::build_archive(&manifest, stage.path(), Default::default(), false)
            .err()
            .expect("incompatible physical export must fail");
    let mismatch = "pkg/C1 has incompatible protocol mode";
    assert!(
        format!("{term_error:#}").contains(mismatch),
        "{term_error:#}"
    );

    // Put the existing JTAG conductor inside the package. Its first pin
    // advertises power as an alternative, while the physical route uses only
    // the selected JTAG internal-link mode. The hardware export is valid.
    let package = &mut body["components"][0];
    let signal = package["terminals"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|terminal| terminal["id"] == "C1")
        .unwrap();
    signal["export"] = json!({"instance": ["inside_tck"], "interface": "a", "bit": 0});
    package["interfaces"]["tck"]["granularity"] = json!("link");
    let power = package["modes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|mode| mode["id"] == "core_rail_in")
        .unwrap()
        .clone();
    fs::write(&spec, body.to_string()).unwrap();
    let trace_spec = source.path().join("recovery.json");
    let mut recovery: Value = serde_json::from_slice(&fs::read(&trace_spec).unwrap()).unwrap();
    let bridge = recovery["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "site-to-die.bridge.v1")
        .unwrap();
    bridge["interfaces"]["tck"]["granularity"] = json!("link");
    let trace = recovery["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "site-to-die.trace-jtag.v1")
        .unwrap();
    trace["modes"].as_array_mut().unwrap().push(power);
    trace["terminals"][0]["modes"] = json!(["jtag", "core_rail_in"]);
    trace["interfaces"]["a"]["granularity"] = json!("link");
    assert_eq!(trace["internal_link"]["mode"], "jtag");
    fs::write(trace_spec, recovery.to_string()).unwrap();
    let hdl = source.path().join("design.v");
    let text = fs::read_to_string(&hdl).unwrap();
    let text = text
        .replace("    st_core die(.clk(clk)", "    wire core_tck;\n    st_trace_jtag inside_tck(.a(tck), .b(core_tck));\n    st_core die(.clk(clk)")
        .replace(".tck(tck), .tms(tms), .tdi(tdi), .tdo(tdo), .vdd(vdd));",
            ".tck(core_tck), .tms(tms), .tdi(tdi), .tdo(tdo), .vdd(vdd));")
        .replace("    st_trace_jtag tck_trace(.a(tck), .b(ball_tck));\n", "")
        .replace(".tck(ball_tck), .tms(ball_tms)", ".tck(tck), .tms(ball_tms)");
    fs::write(hdl, text).unwrap();
    let vendor = source.path().join("vendor/st-package-pins.csv");
    let table = fs::read_to_string(&vendor).unwrap();
    fs::write(vendor, table.replace("C1,tck\n", "C1,a\n")).unwrap();

    let (_stage_archive, _seal, stored) = crate::common::build_physical_archive(&manifest);
    let flat_fabric = stored.fabric().unwrap();
    let model = &stored.model;
    let normalized = fabric_engine::build::routes::ModelSource::new(model, model);
    let power = fabric_engine::build::power::expand_power(&normalized).unwrap();
    assert_eq!(power, flat_fabric.power_network);
    for (rack, node) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let owner = format!("SITE/hall/row/racks[{rack}]/rack/nodes[{node}]/node/board/pkg");
        let package = &flat_fabric.power_network.parts[&owner];
        assert_eq!(package.terminals["C1"].exports, None);
        assert_eq!(
            package.terminals["D1"].exports,
            Some(TerminalRef::new(format!("{owner}/die"), "vdd"))
        );
        assert!(!power.parts.contains_key(&format!("{owner}/inside_tck")));
    }
    let out = tempfile::tempdir().unwrap();
    let archive = out.path().join("mixed-package.graph");
    let build = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(&manifest)
        .args(["--require-checked", "-o"])
        .arg(&archive)
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}");
    let database = archive.join(model_store::MODEL_FILE);
    source.close().unwrap();
    for path in [&archive, &database] {
        let report = saved_cli()
            .arg("validate")
            .arg(path)
            .args(["--require-checked", "--format", "json"])
            .output()
            .unwrap();
        assert!(report.status.success(), "{report:?}");
        let report: Value = serde_json::from_slice(&report.stdout).unwrap();
        assert_eq!(report["authority"]["evidence_level"], "checked");
    }
}
