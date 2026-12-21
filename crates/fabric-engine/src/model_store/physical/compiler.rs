//! Compile a project and pass the checked installation to its snapshot publisher.
use super::writer::Publisher;
use crate::build::{self, BuildCx};
use crate::model_store::{Seal, StoredModel, MODEL_FILE, SEAL_FILE};
use crate::verilog_resolution::{self as resolution, ResolutionLimits};
use anyhow::{ensure, Context, Result};
use fabric_model::optical::ConstraintMode;
use fabric_validate::invariant_descriptors::InvariantViolation;
use fabric_verilog::constraints::Evaluated;
use fabric_verilog::{
    constraints::ConstraintProperty, project::Project, specification::SpecificationRegistry,
};
use serde_json::{json, Value};
use std::{borrow::Cow, collections::BTreeMap, path::Path, sync::Arc};

/// Optional post-publication callbacks supplied by the CLI layer (inventory projection
/// and Lean survivability proof replay).
#[derive(Clone, Copy, Default)]
pub struct ArchiveHooks<'a> {
    pub project_inventory: Option<&'a dyn Fn(&Path, &Path) -> Result<Vec<u8>>>,
    pub certify_survivability: Option<&'a dyn Fn(&Path, &StoredModel, &Seal) -> Result<()>>,
    pub saved_sources: Option<(&'a [crate::model_store::SourceArtifact], &'a [String])>,
    pub allow_failed_graph_checks: bool,
    pub allow_failed_conductor_checks: bool,
}

pub struct BuiltArchive {
    pub seal: Seal,
    pub checks: SourceReport,
}

/// The original check results of this compilation, including disclosure data for
/// rendering them without reloading a model we have just built.
#[derive(Debug)]
pub struct SourceReport {
    pub instances: u128,
    pub terms: usize,
    pub report: fabric_validate::ValidationReport,
    pub producer: fabric_model::disclosures::ProducerDisclosures,
    pub optical: fabric_model::optical::OpticalBudgets,
    pub latency: Option<fabric_model::latency::LatencyBounds>,
    pub pin_lines: Vec<String>,
    pub has_component_disclosures: bool,
}

/// Publish the compact facts into a private build directory before it is made visible.
pub fn build_archive(
    path: &Path,
    directory: &Path,
    constraints: ConstraintMode,
    emit_evidence: bool,
) -> Result<BuiltArchive> {
    build_archive_with(
        path,
        directory,
        constraints,
        emit_evidence,
        ArchiveHooks::default(),
    )
}

/// Publish the compact facts into a private build directory with optional CLI hooks.
pub fn build_archive_with(
    path: &Path,
    directory: &Path,
    constraints: ConstraintMode,
    emit_evidence: bool,
    hooks: ArchiveHooks<'_>,
) -> Result<BuiltArchive> {
    std::fs::create_dir_all(directory.join("trust"))?;
    let output = directory.join(MODEL_FILE);
    let project = Project::load(path)?;
    let mut publisher = Publisher::new(&output, &project)?;
    publisher.set_saved_sources(hooks.saved_sources);
    let mut requires_proof = false;
    let mut checks = None;
    let decision = compile(
        &project,
        constraints,
        hooks.allow_failed_graph_checks,
        hooks.allow_failed_conductor_checks,
        &mut |checked| {
            requires_proof = checked.requires_proof();
            if emit_evidence {
                let evidence = build::term_build::relative_evidence(
                    &project.root,
                    &checked.cx.design().evidence,
                )?;
                std::fs::write(
                    directory.join("elaboration-evidence.json"),
                    serde_json::to_vec_pretty(&evidence)?,
                )?;
            }
            checks = Some(publisher.write(checked)?);
            Ok(())
        },
    )?;
    publisher.finish(&decision, hooks.project_inventory)?;
    let seal = super::seal(&output)?;
    std::fs::write(directory.join(SEAL_FILE), seal.to_json()?)?;
    if requires_proof {
        let certify = hooks
            .certify_survivability
            .context("required survivability proof checker unavailable")?;
        let db = super::open_sealed(&output, &seal)?;
        let stored = super::load_for_graph(&db)?;
        certify(directory, &stored, &seal)?;
    }
    Ok(BuiltArchive {
        seal,
        checks: checks.context("no checked installation was published")?,
    })
}

/// Rebuild from authored inputs and require the exact sealed installation, including
/// its source hashes, constraints, selected bindings and ordered check results.
pub fn rebuild_matching(
    source: &Path,
    directory: &Path,
    constraints: ConstraintMode,
    expected: &Seal,
) -> Result<Seal> {
    rebuild_matching_with(
        source,
        directory,
        constraints,
        expected,
        ArchiveHooks::default(),
    )
}

/// Rebuild from authored inputs with optional CLI hooks and require the exact sealed installation.
pub fn rebuild_matching_with(
    source: &Path,
    directory: &Path,
    constraints: ConstraintMode,
    expected: &Seal,
    hooks: ArchiveHooks<'_>,
) -> Result<Seal> {
    let rebuilt = build_archive_with(source, directory, constraints, false, hooks)?.seal;
    ensure!(
        rebuilt.model_id == expected.model_id,
        "the model was not built from these sources: model id {}, sources give {}",
        expected.model_id,
        rebuilt.model_id,
    );
    Ok(rebuilt)
}

fn compile(
    project: &Project,
    constraints: ConstraintMode,
    allow_failed_graph_checks: bool,
    allow_failed_conductor_checks: bool,
    publish: &mut impl FnMut(CheckedDesign) -> Result<()>,
) -> Result<serde_json::Value> {
    let limits = ResolutionLimits {
        constraints,
        ..Default::default()
    }
    .with_budgets(&project.manifest.resource_budgets);
    let (registry, _) = crate::verilog::read_specifications(project)?;
    let started = std::time::Instant::now();
    let evidence = write_selected(
        project,
        &registry,
        &limits,
        allow_failed_graph_checks,
        allow_failed_conductor_checks,
        publish,
    )?;
    ensure!(
        started.elapsed() <= limits.max_elapsed,
        "parameter search timed out"
    );
    Ok(evidence)
}

fn write_selected(
    project: &Project,
    registry: &SpecificationRegistry,
    limits: &ResolutionLimits,
    allow_failed_graph_checks: bool,
    allow_failed_conductor_checks: bool,
    publish: &mut impl FnMut(CheckedDesign) -> Result<()>,
) -> Result<serde_json::Value> {
    let (candidate, decision) =
        build::uncomposed::with_allow_failed_graph_checks(allow_failed_graph_checks, || {
            resolution::resolve_installation(project, registry, limits)
        })?;
    let installed = &candidate.structure;
    let cx = BuildCx::for_compilation(&installed.blocks, registry)?
        .with_scoped(&installed.constraints)
        .with_cable_modes(&installed.cable_modes);
    Installation {
        project,
        registry,
        cx: &cx,
        evaluated: &installed.constraints,
        physical: Cow::Owned(candidate.model),
        checks: &candidate.checks,
        clauses: &installed.authored_clauses,
        pools: &installed.pools,
        evidence: InstallationEvidence::Ranked {
            bindings: &candidate.bindings,
            assessments: &candidate.choice_assessments,
            term_facts: &candidate.choice_term_facts,
        },
    }
    .check(
        allow_failed_graph_checks,
        allow_failed_conductor_checks,
        publish,
    )?;
    Ok(decision)
}

pub enum InstallationEvidence<'a> {
    Direct(&'a fabric_verilog::elaborate::BlockDesign, &'a Evaluated),
    Ranked {
        bindings: &'a crate::model_store::TermBindings,
        assessments: &'a BTreeMap<String, Value>,
        term_facts: &'a crate::term_graph::TermGraphs,
    },
}

/// Both direct and ranked compilation supply the same checked data to publication.
struct Installation<'a, 'd> {
    project: &'a Project,
    registry: &'a SpecificationRegistry,
    cx: &'a BuildCx<'d>,
    evaluated: &'a Evaluated,
    physical: Cow<'a, fabric_model::normalized::Model>,
    checks: &'a build::term_build::Checks,
    clauses: &'a [Value],
    pools: &'a BTreeMap<String, BTreeMap<String, Vec<String>>>,
    evidence: InstallationEvidence<'a>,
}

/// Borrowed installation data and completed checks consumed by one snapshot publisher.
pub struct CheckedDesign<'a, 'd> {
    pub cx: &'a BuildCx<'d>,
    pub physical: &'a fabric_model::normalized::Model,
    pub clauses: &'a [Value],
    pub pools: &'a BTreeMap<String, BTreeMap<String, Vec<String>>>,
    pub evidence: InstallationEvidence<'a>,
    pub checks: SourceReport,
    pub engineering: &'a build::term_build::Checks,
    pub assessments: BTreeMap<String, Value>,
    pub scoped_assessments: crate::term_graph::TermGraphs,
    pub choices: Vec<crate::verilog_devices::DevicePreferenceClass>,
    pub incomplete: Option<(u128, String)>,
}

impl CheckedDesign<'_, '_> {
    fn requires_proof(&self) -> bool {
        self.clauses
            .iter()
            .any(|clause| clause["rule"] == ConstraintProperty::ProveCableFailures.name())
    }
}

/// A completed engineering check with a negative verdict. Keep the typed findings
/// so machine-readable validation can use the same report as a successful design.
#[derive(Debug)]
pub struct FailedChecks {
    pub component_disclosures: Option<Arc<StoredModel>>,
    pub checks: SourceReport,
    pub violations: Vec<InvariantViolation>,
}

impl std::fmt::Display for FailedChecks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut errors = self
            .checks
            .report
            .checks()
            .iter()
            .filter(|row| !row.passed && row.severity == fabric_validate::CheckSeverity::Error)
            .peekable();
        while let Some(row) = errors.next() {
            write!(f, "[{}] {}", row.check_name(), row.message)?;
            if let Some(details) = &row.details {
                write!(f, " {details:?}")?;
            }
            if errors.peek().is_some() {
                writeln!(f)?;
            }
        }
        Ok(())
    }
}

impl std::error::Error for FailedChecks {}

impl Installation<'_, '_> {
    fn check(
        self,
        allow_failed_graph_checks: bool,
        allow_failed_conductor_checks: bool,
        publish: &mut impl FnMut(CheckedDesign) -> Result<()>,
    ) -> Result<(usize, usize)> {
        let Self {
            project,
            registry,
            cx,
            evaluated,
            physical: installation,
            checks,
            clauses,
            pools,
            evidence,
        } = self;
        let physical = installation.as_ref();
        let design = cx.design();
        let manifest = &project.manifest;
        let (assessments, scoped_assessments) = checks.assessment_facts(cx, physical, evaluated)?;
        let declarations = checks
            .retained_constraints(true)
            .map(serde_json::to_value)
            .transpose()?;
        let disclosures = fabric_model::disclosures::ProducerDisclosures::from_fields(
            assessments.get("isolation_encoding"),
            assessments.get("isolation_constraints"),
            assessments.get("power_budgets"),
            declarations.as_ref(),
        )?;
        let mut violations = Vec::new();
        let mut incomplete_nics = None;
        for &(rule, ref outcome) in &checks.invariants {
            let build::outcome::Outcome::Violated(message) = outcome else {
                continue;
            };
            if rule == "E2:NicCoverage" && project.root.join("import-record.json").is_file() {
                // The publisher matches these open NICs against reviewed observations.
                incomplete_nics = Some((
                    build::root_checks::unconnected_nics(cx, physical)?,
                    message.clone(),
                ));
            } else {
                violations.push(InvariantViolation {
                    invariant: rule,
                    message: message.clone(),
                });
            }
        }
        let report = fabric_validate::composed_report::composed_design_report_with_conductors(
            &checks.design,
            &disclosures,
            &violations,
            &checks.conductor_checks,
        )?
        .into_display_report()?;
        use fabric_model::normalized::Table;
        let mut report = SourceReport {
            instances: design.tree.flat_instances(),
            terms: physical.terms.len(),
            report,
            producer: disclosures,
            optical: checks.optical_budgets.clone(),
            latency: checks.latency_bounds.clone(),
            pin_lines: Vec::new(),
            has_component_disclosures: physical.rows.keys().any(|key| {
                matches!(
                    key.table,
                    Table::ComponentStandIns | Table::ComponentOmissions
                )
            }),
        };
        let blocking = if allow_failed_graph_checks || allow_failed_conductor_checks {
            violations.iter().any(|v| {
                !(allow_failed_graph_checks
                    && matches!(v.invariant, "E7:NonEmptyOutput" | "E2:NicCoverage"))
            }) || report.report.checks().iter().any(|row| {
                let allowed_graph = allow_failed_graph_checks
                    && (row.check_name().starts_with("graph.")
                        || matches!(row.check_name(), "E7:NonEmptyOutput" | "E2:NicCoverage"));
                let allowed_conductor = allow_failed_conductor_checks
                    && checks
                        .conductor_checks
                        .iter()
                        .any(|c| c.check_name() == row.check_name());
                !row.passed
                    && row.severity == fabric_validate::CheckSeverity::Error
                    && !allowed_graph
                    && !allowed_conductor
            })
        } else {
            !report.report.passed()
        };
        if blocking {
            let component_disclosures = report
                .has_component_disclosures
                .then(|| StoredModel::new(installation.into_owned()).map(Arc::new))
                .transpose()?;
            return Err(FailedChecks {
                component_disclosures,
                checks: report,
                violations,
            }
            .into());
        }
        if !manifest.vendor_pin_tables.is_empty() {
            crate::verilog_pin_tables::check_terms(&cx, project, registry)?;
        }

        let bound = cx
            .ids()
            .keys()
            .map(|term| cx.get::<build::parts::Bound>(term))
            .collect::<Result<Vec<_>>>()?;
        report.pin_lines = crate::verilog_pin_tables::lines_of_specifications(
            project,
            bound
                .iter()
                .filter_map(build::parts::bound_of)
                .map(|b| &b.specification),
        );
        let choices = checks.device_preference_classes(cx, evaluated)?;
        publish(CheckedDesign {
            cx,
            physical,
            clauses,
            pools,
            evidence,
            checks: report,
            engineering: checks,
            assessments,
            scoped_assessments,
            choices,
            incomplete: incomplete_nics,
        })?;
        if std::env::var_os("COMPUTWIN_STAGE_TIMING").is_some() {
            let tree = design.tree.summary();
            let mut wire_bits = 0usize;
            let mut wire_runs = 0usize;
            for key in cx.ids().keys() {
                let module = &design.modules[cx.ids().name(key)];
                for bits in module.ports.values().map(|port| &port.bits).chain(
                    module
                        .cells
                        .values()
                        .flat_map(|cell| cell.connections.values()),
                ) {
                    wire_bits += bits.len();
                    wire_runs += bits.runs().len();
                }
            }
            let facts: BTreeMap<_, _> = cx
                .counters()
                .into_iter()
                .map(|(name, count)| {
                    (
                        name,
                        json!({"keys": count.keys_requested, "computes": count.computes}),
                    )
                })
                .collect();
            let work = json!({
                "definitions": tree.module_types,
                "definition_cells": tree.unique_work,
                "placed_cells": tree.flat_instances,
                "wire_bits": wire_bits,
                "wire_runs": wire_runs,
                "claim_placement_listings": cx.claim_placement_listings(),
                "facts": facts,
            });
            eprintln!("physical_build_work {work}");
        }
        let findings = checks
            .isolation_constraints
            .as_ref()
            .map_or(0, |c| c.findings.len());
        let warnings = checks.latency_bounds.as_ref().map_or_else(
            || resolution::optical_warnings_of(&checks.optical_budgets),
            |latency| resolution::constraint_warnings_of(&checks.optical_budgets, latency),
        );
        Ok((findings, warnings))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_rack_and_port_candidates_replay_their_physical_rejections() {
        use crate::model_store::{physical, SavedReportModel};
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = root.join("tests/fixtures/verilog/ranked-rack-pool/design.json");
        let temp = tempfile::tempdir().unwrap();
        build_archive(&source, temp.path(), ConstraintMode::Strict, false).unwrap();
        let (_, db) = physical::open_archive(temp.path()).unwrap();
        let mut stored = physical::load_primary(&db).unwrap();
        let checked = SavedReportModel::from_physical(std::sync::Arc::new(stored.clone())).unwrap();
        assert!(checked.proves_rack_port_faces());
        assert!(checked.proves_fixed_route_fact("fixed_routes"));

        let selection = stored.producer.get_mut("resolution").unwrap();
        let rejected = selection["candidates"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| row["feasible"] == false)
            .unwrap();
        let fabricated = "the selected port cannot reach this rack unit";
        rejected["rejection"] = json!(fabricated);
        rejected["constraint_failure"]["diagnostics"][0]["message"] = json!(fabricated);
        let err = SavedReportModel::from_physical(std::sync::Arc::new(stored))
            .err()
            .unwrap();
        assert!(
            err.to_string()
                .contains("differs from its physical feasibility"),
            "{err:#}"
        );
    }

    #[test]
    fn ranked_installation_replays_authored_evidence_and_physical_route() {
        use crate::model_store::{physical, SavedReportModel};
        let verify = |stored: &StoredModel| {
            SavedReportModel::from_physical(std::sync::Arc::new(stored.clone()))
                .map(|report| report.proves_fixed_route_fact("fixed_routes"))
        };

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = root.join("tests/fixtures/verilog/ranked-route-stock/design.json");
        let temp = tempfile::tempdir().unwrap();
        build_archive(&source, temp.path(), ConstraintMode::Strict, false).unwrap();
        let (_, db) = physical::open_archive(temp.path()).unwrap();
        let mut stored = physical::load_primary(&db).unwrap();
        let capture = &stored.producer["constraint_evaluation"];
        let stock = capture["root"]["obligations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|clause| clause["property"] == "AllowedCableStock")
            .unwrap();
        assert_eq!(
            stock["value"],
            json!(["example.stock-a.v1", "example.stock-b.v1"])
        );
        assert!(verify(&stored).unwrap());

        let original = stored.model.root_facts["fixed_routes"].clone();
        let facts = stored.model.root_facts.get_mut("fixed_routes").unwrap();
        facts["positions"][0]["position_m"][0] = json!(99);
        let err = verify(&stored).unwrap_err();
        assert!(format!("{err:#}").contains("position"), "{err:#}");

        stored
            .model
            .root_facts
            .insert("fixed_routes".into(), original);
        let resolution = stored.producer.get_mut("resolution").unwrap();
        resolution["selected_routes"][0]["segments"] = json!(["a0x", "a0y"]);
        let err = verify(&stored).unwrap_err();
        assert!(
            format!("{err:#}").contains("realized route assignment"),
            "{err:#}"
        );

        let db = rusqlite::Connection::open(temp.path().join("model.sqlite")).unwrap();
        assert_eq!(
            db.execute(
                "update authored_clause set value=? where rule='RT_REQUIRED_ROUTE'",
                [json!(["a0x a0y"]).to_string()],
            )
            .unwrap(),
            1
        );
        assert!(physical::load_primary(&db)
            .unwrap_err()
            .to_string()
            .contains("authored clause differs from installation evidence"));
    }

    #[test]
    fn native_reader_recovers_the_compiled_model_from_the_physical_snapshot() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for design in [
            "tests/fixtures/verilog/direct",
            "tests/fixtures/verilog/switch-tier-instances",
            "examples/designs/lane-shuffle-800g",
        ] {
            let path = root.join(design).join("design.json");
            let project = Project::load(&path).unwrap();
            let tmp = tempfile::tempdir().unwrap();
            let output = tmp.path().join("model.sqlite");
            let mut publisher = Publisher::new(&output, &project).unwrap();
            let mut expected = None;
            let decision = compile(
                &project,
                ConstraintMode::Strict,
                false,
                false,
                &mut |checked| {
                    expected = Some(build::term_build::portable_cells(
                        &project.root,
                        checked.physical.clone(),
                    )?);
                    publisher.write(checked).map(|_| ())
                },
            )
            .unwrap();
            publisher.finish(&decision, None).unwrap();
            let db = rusqlite::Connection::open(output).unwrap();
            let actual = crate::model_store::physical::read_normalized(&db).unwrap();
            let expected = expected.unwrap();
            assert_eq!(expected.terms, actual.terms, "{design}: terms");
            assert_eq!(expected.cells, actual.cells, "{design}: cells");
            assert_eq!(
                expected.contexts, actual.contexts,
                "{design}: placement contexts"
            );
            assert_eq!(expected, actual, "{design}: normalized model");
        }
    }

    #[test]
    fn cross_axis_stock_mode_rejection_in_rack_search_rejects_tampered_verdicts() {
        use crate::model_store::physical;
        let dir = tempfile::tempdir().unwrap();
        let src = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let m100 = json!({"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100_000_000_000u64},"lanes":{"literal":1}});
        let m200 = json!({"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200_000_000_000u64},"lanes":{"literal":1}});
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {"id":"fx.site.v1","revision":"1","kind":"datacenter","source":src,"modes":[]},
                {"id":"fx.rack.v1","revision":"1","kind":"rack","source":src,"modes":[],
                 "facts":{"rack_units":{"value":{"literal":12},"unit":"rack_units"}}},
                {"id":"fx.srv.v1","revision":"1","kind":"computer","source":src,
                 "modes":[m100.clone(), m200.clone()],
                 "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}},
                 "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["u0"]}}},
                 "terminals":[{"id":"u0","logical_index":0,"modes":["eth100","eth200"],"connector":"LcDuplex"}]},
                {"id":"fx.sw.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":src,
                 "modes":[m100.clone(), m200.clone()],
                 "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}},
                 "interfaces":{
                     "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
                     "p_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["po"]}}
                 },
                 "terminals":[
                     {"id":"pa0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
                     {"id":"pa1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"},
                     {"id":"po","logical_index":2,"modes":["eth100","eth200"],"connector":"LcDuplex"}
                 ]},
                {"id":"fx.req.v1","revision":"1","kind":"link_request","source":src,"modes":[],
                 "interfaces":{
                     "a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                     "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}
                 },
                 "terminals":[{"id":"a","modes":[]},{"id":"b","modes":[]}]},
                {"id":"fx.cab100.v1","revision":"1","kind":"cable","source":src,"modes":[m100],
                 "interfaces":{
                     "a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                     "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}
                 },
                 "terminals":[
                     {"id":"a","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
                     {"id":"b","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"}
                 ],
                 "cable":{"medium":"fiber","positions":{"literal":2}},
                 "facts":{"length":{"value":{"literal":5000},"unit":"millimeters"}}},
                {"id":"fx.cab200.v1","revision":"1","kind":"cable","source":src,"modes":[m200],
                 "interfaces":{
                     "a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                     "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}
                 },
                 "terminals":[
                     {"id":"a","logical_index":0,"modes":["eth200"],"connector":"LcDuplex"},
                     {"id":"b","logical_index":1,"modes":["eth200"],"connector":"LcDuplex"}
                 ],
                 "cable":{"medium":"fiber","positions":{"literal":2}},
                 "facts":{"length":{"value":{"literal":5000},"unit":"millimeters"}}}
            ]
        });
        std::fs::write(dir.path().join("specs.json"), specs.to_string()).unwrap();
        std::fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec="fx.sw.v1" *) module sw(inout wire p_a, p_out); endmodule
(* blackbox, rt_spec="fx.req.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec="fx.cab100.v1" *) module cab100(inout wire a, b); endmodule
(* rt_spec="fx.rack.v1" *) module rack_mod(inout wire la, sa, so, ra);
  srv left_a(.uplink(la));
  srv right_a(.uplink(ra));
  sw sw_a(.p_a(sa), .p_out(so));
endmodule
(* rt_spec="fx.site.v1" *) module site_mod;
  wire la, sa, so, ra;
  rack_mod r0(.la(la), .sa(sa), .so(so), .ra(ra));
  cab100 c_la(.a(la), .b(sa));
  link_req c_ra(.a(so), .b(ra));
endmodule
module design; site_mod site(); endmodule
"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_REQUIRE_MODE eth100 [get_nets site/so]\n\
             set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_ALLOWED_RACK_U {5 1} [get_cells site/r0/left_a]\n\
             set_property RT_PREFERRED_RACK_U {5 1} [get_cells site/r0/left_a]\n\
             set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
             set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.cab100.v1 fx.cab200.v1} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.cab200.v1 fx.cab100.v1} [get_cells site/c_ra]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        std::fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specs.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        build_archive(&entry, archive.path(), ConstraintMode::Strict, false).unwrap();
        let (_, clean_db) = physical::open_archive(archive.path()).unwrap();
        let loaded = physical::load_primary(&clean_db).unwrap();
        assert!(loaded.producer["resolution"]["candidates"][1]["rejection"]
            .as_str()
            .unwrap()
            .contains("RT_REQUIRE_MODE"));

        // Tamper 1: Forging rejection message on the mode-rejected stock candidate fails.
        let sqlite_path = archive.path().join("model.sqlite");
        let original_bytes = std::fs::read(&sqlite_path).unwrap();
        {
            let db = rusqlite::Connection::open(&sqlite_path).unwrap();
            let mut res: Value = serde_json::from_str(
                &db.query_row(
                    "select result from assessment where name='resolution'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .unwrap(),
            )
            .unwrap();
            res["candidates"][1]["rejection"] = json!("forged mode rejection");
            res["candidates"][1]["constraint_failure"]["diagnostics"][0]["message"] =
                json!("forged mode rejection");
            db.execute(
                "update assessment set result=? where name='resolution'",
                [res.to_string()],
            )
            .unwrap();
            let err = physical::load_primary(&db).unwrap_err();
            assert!(
                format!("{err:#}").contains("rejection differs from mode physical proof"),
                "{err:#}"
            );
        }

        // Tamper 2: Deleting stock_alternative_bindings leaves candidate 1 unproved and fails.
        std::fs::write(&sqlite_path, &original_bytes).unwrap();
        {
            let db = rusqlite::Connection::open(&sqlite_path).unwrap();
            assert_eq!(
                db.execute(
                    "delete from assessment where name='stock_alternative_bindings'",
                    []
                )
                .unwrap(),
                1
            );
            let err = physical::load_primary(&db).unwrap_err();
            assert!(
                format!("{err:#}").contains(
                    "persisted rack candidate 3 rejection differs from authored rack geometry"
                ),
                "{err:#}"
            );
        }
    }

    #[test]
    fn specialized_block_authored_clauses_replay_and_reject_tampers() {
        use crate::model_store::physical;
        let dir = tempfile::tempdir().unwrap();
        let src = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let m100 = json!({"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100_000_000_000u64},"lanes":{"literal":4}});
        let m400 = json!({"id":"eth400","protocol":"ethernet","rate_bps":{"literal":400_000_000_000u64},"lanes":{"literal":8}});
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {"id":"fx.srv.v1","revision":"1","kind":"computer","source":src,"modes":[m100.clone(), m400.clone()],
                 "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]}}},
                 "terminals":[{"id":"t0","logical_index":0,"modes":["eth100","eth400"],"connector":"LcDuplex"}]},
                {"id":"fx.sw2.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":src,"modes":[m100.clone(), m400.clone()],
                 "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0","t1"]}}},
                 "terminals":[
                     {"id":"t0","logical_index":0,"modes":["eth100","eth400"],"connector":"LcDuplex"},
                     {"id":"t1","logical_index":1,"modes":["eth100","eth400"],"connector":"LcDuplex"}
                 ]},
                {"id":"fx.cab.v1","revision":"1","kind":"cable","source":src,"modes":[m100, m400],
                 "interfaces":{
                     "a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t0"]}},
                     "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["t1"]}}
                 },
                 "terminals":[
                     {"id":"t0","logical_index":0,"modes":["eth100","eth400"],"connector":"LcDuplex"},
                     {"id":"t1","logical_index":1,"modes":["eth100","eth400"],"connector":"LcDuplex"}
                 ],
                 "cable":{"medium":"fiber","positions":{"literal":2}},
                 "facts":{"length":{"value":{"literal":2000},"unit":"millimeters"}}}
            ]
        });
        std::fs::write(dir.path().join("specs.json"), specs.to_string()).unwrap();
        std::fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.srv.v1" *) module srv(inout p); endmodule
(* blackbox, rt_spec="fx.sw2.v1" *) module sw(inout [1:0] p); endmodule
(* blackbox, rt_spec="fx.cab.v1" *) module cab(inout a, inout b); endmodule
module sub_mod(inout ext);
  wire w_s;
  srv u(.p(w_s));
  cab c(.a(w_s), .b(ext));
endmodule
module design;
  wire [1:0] sp;
  sw top_sw(.p(sp));
  sub_mod s_b(.ext(sp[0]));
  sub_mod s_a(.ext(sp[1]));
endmodule
"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("constraints.tcl"),
            "current_block sub_mod {\n  set_property RT_PREFERRED_MODE {eth400 eth100} [get_nets w_s]\n}\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        std::fs::write(
            &entry,
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specs.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        build_archive(&entry, archive.path(), ConstraintMode::Strict, false).unwrap();
        let (_, clean_db) = physical::open_archive(archive.path()).unwrap();
        physical::load_primary(&clean_db).unwrap();

        let sqlite_path = archive.path().join("model.sqlite");
        let original_bytes = std::fs::read(&sqlite_path).unwrap();

        // Tamper 1: Mutating authored_clause value fails verification.
        {
            let db = rusqlite::Connection::open(&sqlite_path).unwrap();
            assert_eq!(
                db.execute(
                    "update authored_clause set value=? where owner='sub_mod'",
                    [json!(["eth100", "eth400"]).to_string()],
                )
                .unwrap(),
                1
            );
            let err = physical::load_primary(&db).unwrap_err();
            assert!(
                format!("{err:#}").contains("authored clause differs from installation evidence"),
                "{err:#}"
            );
        }

        // Tamper 2: Forging derived block definition in constraint_evaluation fails verification.
        std::fs::write(&sqlite_path, &original_bytes).unwrap();
        {
            let db = rusqlite::Connection::open(&sqlite_path).unwrap();
            let mut eval: Value = serde_json::from_str(
                &db.query_row(
                    "select result from assessment where name='constraint_evaluation'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .unwrap(),
            )
            .unwrap();
            for block in eval["blocks"].as_object_mut().unwrap().values_mut() {
                block["definition"] = json!("sub_mod@[000000000000]");
            }
            db.execute(
                "update assessment set result=? where name='constraint_evaluation'",
                [eval.to_string()],
            )
            .unwrap();
            let err = physical::load_primary(&db).unwrap_err();
            assert!(
                format!("{err:#}").contains("authored clause differs from installation evidence"),
                "{err:#}"
            );
        }

        // Tamper 3: Deleting authored_clause fails verification.
        std::fs::write(&sqlite_path, &original_bytes).unwrap();
        {
            let db = rusqlite::Connection::open(&sqlite_path).unwrap();
            assert_eq!(db.execute("delete from authored_clause", []).unwrap(), 1);
            let err = physical::load_primary(&db).unwrap_err();
            assert!(
                format!("{err:#}").contains("authored clauses omit an installation requirement"),
                "{err:#}"
            );
        }
    }
}
