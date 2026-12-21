#![cfg(feature = "verilog")]
//! RT-ARCH-123 geometry: authored `RT_CONNECTOR_POSITION_MM` on both ends of a
//! cable is a hard geometric fact. A cable can never be shorter than the
//! straight-line span between its two connectors, so a stock length below that
//! span is a known contradiction even when no route is assigned. A sufficient
//! stock without a route is not proof of reach: it compiles with no route
//! assignment, leaving routing unassessed. One unpositioned end makes no claim.
//!
//! Oracle: hand-computed spans of the authored millimeter coordinates
//! ((1000,2000,1000) to (5000,2000,1000) is exactly 4000 mm; to (4000,6000,1000)
//! is exactly 5000 mm), independent of the engine's geometry helpers.
use fabric_engine::model_store::{physical, Seal, StoredModel};
use fabric_model::optical::ConstraintMode;
use serde_json::{json, Value};
use std::{fs, path::Path};

/// Lines 3-4 position the unrelated cable 100 mm apart: always reachable.
const NEAR: &str = "set_property RT_CONNECTOR_POSITION_MM {100 100 100} [get_pins site/near_left/uplink]\nset_property RT_CONNECTOR_POSITION_MM {200 100 100} [get_pins site/near_right/uplink]\n";
const LEFT: &str =
    "set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/left/uplink]\n";

fn right(x: i64, y: i64) -> String {
    format!("set_property RT_CONNECTOR_POSITION_MM {{{x} {y} 1000}} [get_pins site/right/uplink]\n")
}

/// The `direct` fixture wrapped in a datacenter site with explicit context.
fn project(script: &str, stock_mm: u64) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let path = dir.path().join("design.v");
    let design = fs::read_to_string(&path).unwrap().replace(
        "module design;",
        "(* rt_spec = \"example.site.v1\" *) module site;",
    );
    fs::write(
        path,
        format!(
            "{}\nmodule design; site site(); endmodule\n",
            // A second, unrelated cable whose clauses must never be blamed.
            design.replace(
                "    fiber cable(",
                "    wire near_a, near_b;\n    server near_left(.uplink(near_a));\n    server near_right(.uplink(near_b));\n    fiber near(.a(near_a), .b(near_b));\n    fiber cable("
            )
        ),
    )
    .unwrap();
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(specs["components"][1]["kind"], "cable");
    specs["components"][1]["facts"]["length"]["value"]["literal"] = json!(stock_mm);
    specs["components"].as_array_mut().unwrap().push(json!({
        "id":"example.site.v1","revision":"1","kind":"datacenter",
        "source":{"title":"Explicit configured geometry","reference":"fixture","revision":"1"},
        "physical_context":{
            "facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,10,10]}}]},
            "pathways":[],
            "route_policies":[]
        }
    }));
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let path = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let domains = "\ncreate_network_domain _d0\n\
                   set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left/uplink] [get_pins site/right/uplink]] [get_domains _d0]\n\
                   create_network_domain _d1\n\
                   set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/near_left/uplink] [get_pins site/near_right/uplink]] [get_domains _d1]\n";
    fs::write(
        dir.path().join("constraints.tcl"),
        format!("{script}{domains}"),
    )
    .unwrap();
    dir
}

struct CompiledReach {
    source_dir: tempfile::TempDir,
    archive_dir: tempfile::TempDir,
    seal: Seal,
    stored: StoredModel,
    fabric: fabric_model::FabricDef,
}

fn compile(script: &str, stock_mm: u64) -> anyhow::Result<CompiledReach> {
    let source_dir = project(script, stock_mm);
    let archive_dir = tempfile::tempdir()?;
    let built = physical::build_archive(
        &source_dir.path().join("design.v"),
        archive_dir.path(),
        ConstraintMode::Strict,
        false,
    )?;
    let (_, db) = physical::open_archive(archive_dir.path())?;
    let stored = physical::load_primary(&db)?;
    let fabric = stored.fabric()?;
    Ok(CompiledReach {
        source_dir,
        archive_dir,
        seal: built.seal,
        stored,
        fabric,
    })
}

/// The hard rejection: its message and the exact typed clauses with sources.
fn rejection(script: &str, stock_mm: u64) -> (String, Vec<(String, String, Option<u32>)>) {
    use fabric_engine::verilog_constraints::ConstraintRejection;
    use fabric_engine::verilog_resolution::ResolutionFailure;
    use fabric_verilog::constraint_diagnostics::ConstraintFailureClass;
    let error = match compile(script, stock_mm) {
        Ok(_) => panic!("stock {stock_mm} mm below the authored connector span must reject"),
        Err(error) => error,
    };
    let failure = if let Some(ResolutionFailure::Infeasible(candidates)) =
        error.downcast_ref::<ResolutionFailure>()
    {
        candidates[0]
            .constraint_failure
            .as_ref()
            .expect("typed constraint failure")
            .clone()
    } else if let Some(rejection) = error.downcast_ref::<ConstraintRejection>() {
        rejection.0.clone()
    } else {
        panic!("a known geometric contradiction is a hard rejection, not missing facts: {error:#}");
    };
    assert_eq!(failure.class, ConstraintFailureClass::HardRequirement);
    let diagnostic = &failure.diagnostics[0];
    let clauses = diagnostic
        .obligations
        .iter()
        .map(|o| {
            let source = &o.source_refs[0];
            (
                o.property.clone(),
                source.document.path.clone(),
                source.line,
            )
        })
        .collect();
    (diagnostic.message.clone(), clauses)
}

#[test]
fn stock_shorter_than_the_authored_connector_span_rejects_without_a_route() {
    for (script, span_mm) in [
        (format!("{LEFT}{}{NEAR}", right(5000, 2000)), 4000u64),
        (format!("{LEFT}{}{NEAR}", right(4000, 6000)), 5000),
    ] {
        // One centimeter short of the exact span rejects, naming the cable,
        // both authored clauses and their source lines.
        let (message, clauses) = rejection(&script, span_mm - 10);
        let span = format!("straight-line span {} m", span_mm / 1000);
        for needle in ["site/cable", &span] {
            assert!(message.contains(needle), "{needle}: {message}");
        }
        let clause = |line| {
            (
                "RT_CONNECTOR_POSITION_MM".to_owned(),
                "constraints.tcl".to_owned(),
                Some(line),
            )
        };
        assert_eq!(clauses, vec![clause(1), clause(2)]);
        // The exact span and anything longer reach; with no route assigned,
        // routing stays unassessed rather than becoming a fabricated route.
        for stock in [span_mm, span_mm + 2000] {
            let compiled = compile(&script, stock)
                .unwrap_or_else(|error| panic!("stock {stock} reaches {span_mm}: {error:#}"));
            assert!(compiled.fabric.cable_route_assignments.is_empty());
            assert_eq!(
                compiled
                    .fabric
                    .connectors
                    .iter()
                    .filter(|c| c.position.is_some())
                    .count(),
                4
            );
            // Reopen and rebuild re-derive the same decision from captured facts.
            let replay_dir = tempfile::tempdir().unwrap();
            let replayed = physical::rebuild_matching(
                &compiled.source_dir.path().join("design.v"),
                replay_dir.path(),
                ConstraintMode::Strict,
                &compiled.seal,
            )
            .unwrap();
            assert_eq!(replayed.model_id, compiled.seal.model_id);
            assert_eq!(replayed.sha256, compiled.seal.sha256);
        }
    }
}

#[test]
fn one_unpositioned_end_makes_no_reach_claim() {
    let compiled = compile(LEFT, 100).unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(
        compiled
            .fabric
            .connectors
            .iter()
            .filter(|c| c.position.is_some())
            .count(),
        1
    );
}

#[test]
fn persisted_stock_forgery_below_the_span_rejects_on_reopen() {
    let compiled = compile(&format!("{LEFT}{}", right(5000, 2000)), 6000).unwrap();
    // 1. Tampering with the sealed SQLite specification facts breaks the SHA-256 seal.
    let sqlite_path = compiled.archive_dir.path().join("model.sqlite");
    let db = rusqlite::Connection::open(&sqlite_path).unwrap();
    db.execute(
        "update component_specification set value = replace(value, '6000', '3000')",
        [],
    )
    .unwrap();
    drop(db);
    assert!(
        physical::open_sealed(&sqlite_path, &compiled.seal).is_err(),
        "forged SQLite must fail seal verification"
    );

    // 2. Forging the source stock length below the 4 m straight-line span rejects rebuild
    //    with the exact straight-line span contradiction.
    let specs_path = compiled.source_dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&specs_path).unwrap()).unwrap();
    specs["components"][1]["facts"]["length"]["value"]["literal"] = json!(3000);
    fs::write(&specs_path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let error = format!(
        "{:#}",
        physical::rebuild_matching(
            &compiled.source_dir.path().join("design.v"),
            replay_dir.path(),
            ConstraintMode::Strict,
            &compiled.seal,
        )
        .unwrap_err()
    );
    assert!(error.contains("straight-line span"), "{error}");
    let _ = &compiled.stored;
}

fn pin(end: &str, [x, y, z]: [i64; 3]) -> String {
    format!("set_property RT_CONNECTOR_POSITION_MM {{{x} {y} {z}}} [get_pins site/{end}/uplink]\n")
}

/// RT-ARCH-754: an exact 5000 mm span off the origin. The f64 meter
/// computation overstated it as 501 cm, so 5000 mm stock was rejected with a
/// fabricated 5010 mm span.
#[test]
fn whole_centimeter_span_off_the_origin_reaches_its_exact_stock() {
    let script = format!(
        "{}{}",
        pin("left", [1000, 2000, 3066]),
        pin("right", [1000, 2000, 8066])
    );
    let compiled = compile(&script, 5000).unwrap_or_else(|error| panic!("{error:#}"));
    assert!(compiled.fabric.cable_route_assignments.is_empty());
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = physical::rebuild_matching(
        &compiled.source_dir.path().join("design.v"),
        replay_dir.path(),
        ConstraintMode::Strict,
        &compiled.seal,
    )
    .unwrap();
    assert_eq!(replayed.model_id, compiled.seal.model_id);

    let (message, clauses) = rejection(&script, 4990);
    assert!(
        message.contains("straight-line span 5 m between"),
        "{message}"
    );
    assert_eq!(clauses.len(), 2, "{clauses:?}");
}

/// RT-ARCH-754: the rejection prints the exact span, rounded up to a whole
/// nanometer (RT-ARCH-797), not the centimeter reach times ten.
/// sqrt(2000^2 + 40^2) is 2000.399960008 mm, so 2_000_399_961 nm.
#[test]
fn span_message_reports_the_rounded_up_exact_nanometer_span() {
    let script = format!("{LEFT}{}", right(3000, 2040));
    let (message, _) = rejection(&script, 2000);
    assert!(
        message.contains("straight-line span 2.000399961 m between"),
        "{message}"
    );
    assert!(!message.contains("2.01 m"), "{message}");
    compile(&script, 2010).unwrap_or_else(|error| panic!("{error:#}"));
}
