#![cfg(feature = "verilog")]
//! RT-ARCH-124: plane contracts discharged under explicit permitted choices
//! (RT-ARCH-742). Four finite top-level parameters choose which of two leaves
//! (`a` or `b`, in the server's own rack) each NIC is cabled to. The contract
//! must reject exactly the candidates that contradict it, and infeasibility is
//! claimed only after every candidate is discharged.
//!
//! The independent oracle below uses only the authored wiring rule and the
//! closure rule of the plane model. Trunks join leaf `a` of both racks and
//! leaf `b` of both racks, so a plane's two NICs reach each other only on one
//! leaf letter, and a plane is the set of leaf letters its NICs chose, in both
//! racks (a plane that claims a trunk claims the leaf at its far end). Two
//! planes share a switch and a trunk exactly when they chose the same letter.
//! It does not call engine code.
use fabric_engine::verilog_resolution::ResolutionFailure;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const PARAMETERS: [&str; 4] = ["L0", "L1", "R0", "R1"];

/// Plane contract clauses of the generated design.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Isolation {
    Off,
    /// Default severity: a violation rejects the candidate.
    Error,
    /// RT_CONTRACT_SEVERITY warning: a violation is an accepted finding.
    Warning,
}

fn project(domains: &BTreeMap<&str, Vec<u64>>, isolation: Isolation) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let library = std::fs::read_to_string(root.join("libraries/devices/fabric.v"))
        .unwrap()
        .replace(
            "module rt_server(inout wire uplink)",
            "module rt_server(inout wire [1:0] uplink)",
        );
    std::fs::write(dir.path().join("fabric.v"), library).unwrap();
    let mut specs: Value = serde_json::from_slice(
        &std::fs::read(root.join("specifications/illustrative.json")).unwrap(),
    )
    .unwrap();
    let server = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["id"] == "illustrative.server.v1")
        .unwrap();
    server["interfaces"]["uplink"]["binding"]["terminals"] = json!(["nic0", "nic1"]);
    let mut nic1 = server["terminals"][0].clone();
    nic1["id"] = json!("nic1");
    nic1["logical_index"] = json!(1);
    server["terminals"].as_array_mut().unwrap().push(nic1);
    let panel_specs: Value = serde_json::from_slice(
        &std::fs::read(root.join("tests/fixtures/verilog/panels/devices.json")).unwrap(),
    )
    .unwrap();
    let mut rack = panel_specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "fixture.rack.v1")
        .unwrap()
        .clone();
    rack["modes"] = json!([{"id":"eth100", "protocol":"ethernet", "rate_bps":{"literal":100000000000u64}, "lanes":{"literal":1}}]);
    specs["components"].as_array_mut().unwrap().push(rack);
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    // A NIC is cabled to leaf `a` (choice 0) or leaf `b` (choice 1) of its server's rack.
    let choice = |name: &str, nic: &str, rack: &str, port: u32| {
        format!(
            " generate if ({name}==0) begin: {name}_path rt_fiber #(.LENGTH_MM(1000)) c(.a({nic}),.b({rack}a[{port}]));\n \
             end else begin: {name}_path rt_fiber #(.LENGTH_MM(1000)) c(.a({nic}),.b({rack}b[{port}])); end endgenerate\n"
        )
    };
    let parameters = PARAMETERS
        .iter()
        .map(|p| format!("parameter {p}=0"))
        .collect::<Vec<_>>()
        .join(", ");
    let overrides = PARAMETERS
        .iter()
        .map(|p| format!(".{p}({p})"))
        .collect::<Vec<_>>()
        .join(",");
    std::fs::write(
        dir.path().join("design.v"),
        format!(
            r#"
(* rt_spec="fixture.rack.v1" *) module rack(inout wire [2:0] a,b);
 wire [15:0] pa,pc; assign a=pa[2:0]; assign b=pc[2:0];
 rt_leaf16 leaf_a(.p(pa)); rt_leaf16 leaf_b(.p(pc));
endmodule
module network #({parameters});
 wire [2:0] aa,ab,ba,bb; wire [1:0] l,r;
 rack rack_a(.a(aa),.b(ab)); rack rack_b(.a(ba),.b(bb));
 rt_server left(.uplink(l)); rt_server right(.uplink(r));
{}{}{}{} rt_fiber #(.LENGTH_MM(6000)) plane_zero(.a(aa[2]),.b(ba[2]));
 rt_fiber #(.LENGTH_MM(6000)) plane_one(.a(ab[2]),.b(bb[2]));
endmodule
module design #({parameters}); network #({overrides}) net(); endmodule
"#,
            choice("L0", "l[0]", "a", 0),
            choice("L1", "l[1]", "a", 1),
            choice("R0", "r[0]", "b", 0),
            choice("R1", "r[1]", "b", 1),
        ),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("design.json"),
        json!({
            "format":"computwin.design.v1", "top":"design", "sources":["design.v", "fabric.v"],
            "specifications":["devices.json"], "constraints":["constraints.tcl"],
            "parameter_domains": domains
        })
        .to_string(),
    )
    .unwrap();
    let mut script = String::new();
    for plane in 0..2 {
        script.push_str(&format!("create_network_domain plane{plane}\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins {{net/left/uplink[{plane}]}}] [get_pins {{net/right/uplink[{plane}]}}]] [get_domains plane{plane}]\n"));
    }
    if isolation != Isolation::Off {
        script.push_str("set_property RT_PLANE_FROM_DOMAIN [get_domains plane0] [create_plane plane0]\nset_property RT_PLANE_FROM_DOMAIN [get_domains plane1] [create_plane plane1]\nset c [create_contract independent_planes]\nset_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $c\nset_property RT_CONTRACT_DISJOINT {switch cable} $c\n");
    }
    if isolation == Isolation::Warning {
        script.push_str("set_property RT_CONTRACT_SEVERITY warning $c\n");
    }
    std::fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    dir
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Feasible,
    /// A plane's two NICs sit on different leaf letters, so they cannot reach each other.
    Unreachable,
    /// The two planes share a leaf letter: a switch and a trunk in both racks.
    SharedLeaf,
}

/// Findings per shared leaf letter: its leaf in each of the two racks and its trunk.
const FINDINGS_PER_SHARED_LETTER: usize = 3;

/// Oracle over (L0, L1, R0, R1) in canonical (sorted parameter name) order:
/// the verdict and the number of accepted contract findings.
fn oracle(choice: [u64; 4], isolation: Isolation) -> (Verdict, usize) {
    let [l0, l1, r0, r1] = choice;
    if l0 != r0 || l1 != r1 {
        return (Verdict::Unreachable, 0);
    }
    // Plane 0 sits on leaf letter L0 (= R0), plane 1 on L1 (= R1).
    if isolation == Isolation::Off || l0 != l1 {
        return (Verdict::Feasible, 0);
    }
    match isolation {
        Isolation::Warning => (Verdict::Feasible, FINDINGS_PER_SHARED_LETTER),
        _ => (Verdict::SharedLeaf, 0),
    }
}

fn assignments(domains: &BTreeMap<&str, Vec<u64>>) -> Vec<[u64; 4]> {
    let mut result = vec![[0u64; 4]];
    for (index, name) in PARAMETERS.iter().enumerate() {
        let mut next = Vec::new();
        for partial in result {
            for value in &domains[name] {
                let mut item = partial;
                item[index] = *value;
                next.push(item);
            }
        }
        result = next;
    }
    result.sort_unstable();
    result
}

fn parameters(candidate: &fabric_engine::verilog_resolution::CandidateOutcome) -> [u64; 4] {
    PARAMETERS.map(|name| {
        serde_json::to_value(&candidate.parameters[name])
            .unwrap()
            .as_u64()
            .unwrap_or_else(|| panic!("{name}: {:?}", candidate.parameters[name]))
    })
}

fn check(domains: &BTreeMap<&str, Vec<u64>>, isolation: Isolation) -> usize {
    let expected = assignments(domains)
        .into_iter()
        .map(|choice| {
            let (verdict, findings) = oracle(choice, isolation);
            (choice, verdict, findings)
        })
        .collect::<Vec<_>>();
    let dir = project(domains, isolation);
    let result = crate::phys::build(&dir.path().join("design.v"));
    let compare = |candidates: &[fabric_engine::verilog_resolution::CandidateOutcome]| {
        assert_eq!(candidates.len(), expected.len());
        for (engine, (choice, verdict, findings)) in candidates.iter().zip(&expected) {
            assert_eq!(parameters(engine), *choice);
            assert_eq!(
                serde_json::to_value(engine).unwrap()["isolation_findings"]
                    .as_u64()
                    .unwrap_or(0),
                *findings as u64,
                "{choice:?}"
            );
            assert_eq!(engine.feasible, *verdict == Verdict::Feasible, "{choice:?}");
            let reason = engine.rejection.as_deref().unwrap_or_default();
            match verdict {
                Verdict::Feasible => assert!(engine.rejection.is_none()),
                Verdict::Unreachable => {
                    assert!(reason.contains("are unreachable"), "{choice:?}: {reason}")
                }
                Verdict::SharedLeaf => {
                    assert!(
                        reason.contains("plane contract independent_planes"),
                        "{choice:?}: {reason}"
                    )
                }
            }
            if *verdict != Verdict::Feasible {
                let failure = engine.constraint_failure.as_ref().expect("typed rejection");
                failure.validate().unwrap();
                let property = if *verdict == Verdict::SharedLeaf {
                    "RT_CONTRACT"
                } else {
                    "RT_REACHABILITY_TERMINALS"
                };
                assert!(failure.diagnostics[0]
                    .obligations
                    .iter()
                    .any(|o| o.property.starts_with(property) && !o.source_refs.is_empty()));
            }
        }
    };
    // The first canonical feasible candidate with the fewest findings.
    let first = expected
        .iter()
        .filter(|(_, v, _)| *v == Verdict::Feasible)
        .min_by_key(|(_, _, findings)| *findings);
    match (first, result) {
        (Some((choice, _, findings)), Ok(design)) => {
            let resolution = design.resolution();
            compare(&resolution.candidates);
            assert_eq!(
                PARAMETERS.map(|name| serde_json::to_value(&resolution.selected[name])
                    .unwrap()
                    .as_u64()
                    .unwrap()),
                *choice
            );
            assert_eq!(design.isolation_constraints().findings.len(), *findings);
            if let Some(token) = design.producer_fact("isolation_encoding") {
                assert_eq!(token, fabric_model::isolation::ISOLATION_FINDINGS_ENCODING);
            }
            design.assert_round_trip();
        }
        (None, Err(error)) => match error.downcast_ref::<ResolutionFailure>() {
            Some(ResolutionFailure::Infeasible(candidates)) => compare(candidates),
            _ => panic!("expected exhaustive infeasibility, got {error:#}"),
        },
        (Some(choice), Err(error)) => panic!("oracle feasible {choice:?}, engine: {error:#}"),
        (None, Ok(design)) => panic!(
            "oracle infeasible, engine selected {:?}",
            design.resolution().selected
        ),
    }
    expected.len()
}

fn domains(values: [&[u64]; 4]) -> BTreeMap<&'static str, Vec<u64>> {
    PARAMETERS
        .iter()
        .zip(values)
        .map(|(name, v)| (*name, v.to_vec()))
        .collect()
}

#[test]
fn exhaustive_isolation_choice_oracle_rejects_exact_contradictions_only() {
    // 16 candidates, two feasible (twelve are unreachable, two share a leaf letter); the
    // canonical first is (0, 1, 0, 1).
    assert_eq!(check(&domains([&[0, 1]; 4]), Isolation::Error), 16);
    // Control: without a contract the four reachable candidates are feasible.
    assert_eq!(check(&domains([&[0, 1]; 4]), Isolation::Off), 16);
    // Plane 0 is on leaf `a` in every candidate: exhaustive infeasibility.
    assert_eq!(
        check(&domains([&[0], &[0], &[0, 1], &[0, 1]]), Isolation::Error),
        4
    );
    // Fixed single candidate, feasible.
    assert_eq!(
        check(&domains([&[0], &[1], &[0], &[1]]), Isolation::Error),
        1
    );
}

fn edit(dir: &tempfile::TempDir, change: impl FnOnce(String) -> String) {
    let path = dir.path().join("design.v");
    std::fs::write(&path, change(std::fs::read_to_string(&path).unwrap())).unwrap();
}
fn compile(dir: &tempfile::TempDir) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    crate::phys::build(&dir.path().join("design.v"))
}

/// RT-ARCH-742: clean wiring compiles with no findings and round trips; a
/// crosslink between the planes' leaves makes them share a switch and a cable.
#[test]
fn crosslink_between_plane_leaves_violates_the_contract() {
    let dir = project(&domains([&[0], &[1], &[0], &[1]]), Isolation::Error);
    let compiled = compile(&dir).unwrap_or_else(|e| panic!("{e:#}"));
    assert!(compiled.isolation_constraints().findings.is_empty());
    compiled.assert_round_trip();
    let dir = project(&domains([&[0], &[1], &[0], &[1]]), Isolation::Error);
    edit(&dir, |s| {
        s.replace(
            " rt_leaf16 leaf_a(.p(pa)); rt_leaf16 leaf_b(.p(pc));",
            " rt_leaf16 leaf_a(.p(pa)); rt_leaf16 leaf_b(.p(pc));\n rt_fiber #(.LENGTH_MM(1000)) cross(.a(pa[5]),.b(pc[5]));",
        )
    });
    let error = format!("{:#}", compile(&dir).unwrap_err());
    assert!(
        error.contains("plane contract independent_planes"),
        "{error}"
    );
}

/// RT-ARCH-765: under `warning`, a feasible candidate with fewer accepted
/// findings ranks first, so warning selects what error would whenever a clean
/// candidate exists.
#[test]
fn warning_severity_prefers_a_candidate_without_isolation_findings() {
    // Selects (0, 1, 0, 1), as under error.
    assert_eq!(check(&domains([&[0, 1]; 4]), Isolation::Warning), 16);
    // (0, 0, 0, 0) is earlier but shares a leaf letter.
    assert_eq!(
        check(&domains([&[0], &[0, 1], &[0], &[0, 1]]), Isolation::Warning),
        4
    );
    // Every candidate violates: (0, 0, 0, 0) with one shared leaf letter.
    assert_eq!(
        check(&domains([&[0], &[0], &[0], &[0]]), Isolation::Warning),
        1
    );
}

fn build_stored(
    domains: [&[u64]; 4],
    isolation: Isolation,
) -> fabric_engine::model_store::StoredModel {
    let dir = project(&self::domains(domains), isolation);
    let design =
        crate::phys::build(&dir.path().join("design.v")).unwrap_or_else(|e| panic!("{e:#}"));
    let (stored, _) = design.reopen().unwrap();
    stored
}

fn candidate<'a>(value: &'a mut Value, choice: [u64; 4]) -> &'a mut Value {
    value["candidates"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| {
            PARAMETERS
                .iter()
                .zip(choice)
                .all(|(name, v)| c["parameters"][*name] == v)
        })
        .unwrap()
}

fn verify_selection(stored: &fabric_engine::model_store::StoredModel) -> anyhow::Result<()> {
    let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(stored.producer["resolution"].clone())?;
    let has_warning_contract = stored.constraint_declarations()?.is_some_and(|c| {
        c.obligations.iter().any(|o| {
            o.property == fabric_verilog::constraints::ConstraintProperty::ContractSeverity
                && o.value == fabric_verilog::constraints::ConstraintValue::Text("warning".into())
        })
    });
    for c in &resolution.candidates {
        anyhow::ensure!(
            c.feasible || c.isolation_findings == 0,
            "isolation finding count on an infeasible candidate"
        );
        anyhow::ensure!(
            c.isolation_findings == 0 || has_warning_contract,
            "isolation finding counts require an RT_CONTRACT_SEVERITY warning contract"
        );
    }
    let best = resolution
        .candidates
        .iter()
        .filter(|c| c.feasible)
        .min_by_key(|c| {
            (
                c.isolation_findings,
                c.constraint_warnings,
                c.objective_ranks.clone(),
            )
        })
        .ok_or_else(|| anyhow::anyhow!("no feasible candidate"))?;
    let actual_findings = stored.disclosures()?.isolation_findings.len();
    anyhow::ensure!(
        best.parameters == resolution.selected && best.isolation_findings == actual_findings,
        "persisted resolution selection differs from the recorded canonical optimum"
    );
    Ok(())
}

#[test]
fn persisted_selection_must_be_the_recorded_optimum_with_its_finding_count() {
    let warning = build_stored([&[0, 1]; 4], Isolation::Warning);
    verify_selection(&warning).unwrap();
    let reject = |stored: fabric_engine::model_store::StoredModel, expected: &str| {
        let error = format!(
            "{:#}",
            verify_selection(&stored)
                .err()
                .expect("tampered selection must be rejected")
        );
        assert!(error.contains(expected), "{expected}: {error}");
    };
    let mut tampered = warning.clone();
    candidate(
        tampered.producer.get_mut("resolution").unwrap(),
        [0, 1, 0, 1],
    )["isolation_findings"] = json!(2);
    reject(tampered, "differs from the recorded canonical optimum");
    let mut tampered = warning.clone();
    candidate(
        tampered.producer.get_mut("resolution").unwrap(),
        [0, 0, 0, 0],
    )["isolation_findings"] = json!(0);
    reject(tampered, "differs from the recorded canonical optimum");
    let mut tampered = warning;
    candidate(
        tampered.producer.get_mut("resolution").unwrap(),
        [0, 0, 1, 0],
    )["isolation_findings"] = json!(1);
    reject(
        tampered,
        "isolation finding count on an infeasible candidate",
    );
    let mut error_mode = build_stored([&[0, 1]; 4], Isolation::Error);
    verify_selection(&error_mode).unwrap();
    candidate(
        error_mode.producer.get_mut("resolution").unwrap(),
        [0, 1, 0, 1],
    )["isolation_findings"] = json!(1);
    reject(
        error_mode,
        "isolation finding counts require an RT_CONTRACT_SEVERITY warning contract",
    );
}
