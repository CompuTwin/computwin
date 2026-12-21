//! The normalized model, producer evidence, and checks for a resolved design.

use super::model_checks::PersistedReport;
use super::outcome::Outcome;
use super::root_checks::RootReport;
use super::BuildCx;
use crate::model_store::{SourceArtifact, StoredModel, TermBindings};
use anyhow::{Context, Result};
use fabric_analysis::check_summary::DesignSummaries;
use fabric_model::disclosures::ProducerDisclosures;
use fabric_model::optical::ConstraintMode;
use fabric_model::optical::OpticalBudgets;
use fabric_verilog::elaborate::Evidence;
use fabric_verilog::project::Project;
use std::path::{Path, PathBuf};

fn sampled_nic_diagnostic(stored: &StoredModel, count_only: &str) -> Result<(usize, String)> {
    use fabric_model::check_words::nics_not_connected;
    let (missing, names) = crate::term_graph::nic_coverage::sample(stored)?;
    anyhow::ensure!(
        count_only == nics_not_connected(missing, &[]),
        "term graph finds {missing} uncovered NICs, while the invariant reports {count_only}"
    );
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    Ok((missing, nics_not_connected(missing, &names)))
}

/// What the ladder decided: every row passed or is not applicable.
#[derive(Debug, Clone)]
pub struct Checks {
    pub root: RootReport,
    pub persisted: PersistedReport,
    pub invariants: Vec<(&'static str, Outcome)>,
    pub conductor: Outcome,
    pub conductor_checks: Vec<fabric_validate::CheckResult>,
    /// The seven design rows as summaries; a row that fails is worded by whoever reads them
    /// (`composed_design_report`).
    pub design: DesignSummaries,
    pub optical_budgets: OpticalBudgets,
    /// The power budgets the build assessed, one per scope (RT-ARCH-1019).
    pub power_budgets: Vec<fabric_model::power::PowerBudgetAssessment>,
    pub(crate) power_budget_membership: super::power_membership::Membership,
    pub(crate) bandwidth_facts: super::bandwidth::Facts,
    /// The latency bounds of the domains assessed for latency, each folded per term
    /// (RT-ARCH-1007), with the findings a warn build records as their messages; `None` when the
    /// design bounds no latency. The model holds them beside the optical budgets.
    pub latency_bounds: Option<fabric_model::latency::LatencyBounds>,
    /// The declaring terms and represented placements of the assessed domains, in report order.
    pub(crate) latency_bound_contexts: Vec<super::domains::BoundContext>,
    pub(crate) hop_bounds: super::hop_bound::HopFacts,
    pub(crate) wiring_hop_capture: Option<crate::verilog_wiring::WiringHopCapture>,
    /// Accepted isolation findings and contract records when the ladder checked them.
    pub isolation_constraints: Option<crate::verilog_isolation::IsolationConstraints>,
    /// The authored declarations that identify the planes and members of each judged contract.
    pub isolation_declarations: Option<fabric_verilog::constraints::ConstraintSet>,
    /// The chosen exact device bindings and the clauses that assessed them.
    pub(crate) device_preference_assessments: crate::verilog_devices::Choices,
    pub(crate) installed_stock_preferences: Vec<crate::verilog_constraints::PreferenceAssessment>,
    pub(crate) scoped_stock_ranks: Option<crate::model_store::resolution_ranks::StockRanks>,
    pub(crate) device_declarations: Option<fabric_verilog::constraints::ConstraintSet>,
    pub(crate) bandwidth_resolved: Option<super::path_classes::ResolvedLinkModes>,
}

impl Checks {
    fn needs_cable_positions(&self, model: &fabric_model::normalized::Model) -> bool {
        self.design.cable_reach.cables <= fabric_analysis::cable_reach::MAX_ASSESSED_CABLES as u64
            && (super::fixed_routes_terms::has_stored_positions(model)
                || super::rack_reach::has_enveloped_assembly_reach(model))
    }

    fn missing_nics(&mut self) -> Option<&mut String> {
        self.invariants
            .iter_mut()
            .find_map(|(rule, outcome)| match (*rule, outcome) {
                ("E2:NicCoverage", Outcome::Violated(message)) => Some(message),
                _ => None,
            })
    }

    /// Finish checks that depend on placed cable ends or need a named NIC witness.
    fn check_placed_endpoints(
        &mut self,
        stored: StoredModel,
        positions: bool,
    ) -> Result<StoredModel> {
        if let Some(message) = self.missing_nics() {
            *message = sampled_nic_diagnostic(&stored, message)?.1;
        }
        if !positions {
            return Ok(stored);
        }
        let stored = std::sync::Arc::new(stored);
        let budget = fabric_analysis::cable_reach::MAX_ASSESSED_CABLES as u128;
        if let Some(input) =
            crate::scoped_records::ScopedRecords::built_located_cable_reach_input(&stored, budget)?
        {
            let summary = fabric_analysis::cable_reach::summarize_cable_length_feasibility(&input);
            self.design.cable_reach.positioned = Some(Box::new(summary));
        }
        std::sync::Arc::into_inner(stored).context("the route check holds a model reader")
    }

    /// Resolve placed endpoints from the normalized wiring before the direct report is worded.
    pub fn finish_direct_endpoints(
        &mut self,
        model: fabric_model::normalized::Model,
        cx: &BuildCx<'_>,
    ) -> Result<fabric_model::normalized::Model> {
        let positions = self.needs_cable_positions(&model);
        if !positions && self.missing_nics().is_none() {
            return Ok(model);
        }
        let mut stored = StoredModel::new(model)?;
        if positions {
            stored.bindings = term_bindings(cx)?;
        }
        stored.graph = crate::term_graph::derive::derive(&stored)?;
        Ok(self.check_placed_endpoints(stored, positions)?.model)
    }

    /// Resolve placed endpoints reusing already-captured component bindings.
    pub(crate) fn finish_endpoints_with_bindings(
        &mut self,
        model: fabric_model::normalized::Model,
        bindings: &TermBindings,
    ) -> Result<fabric_model::normalized::Model> {
        let positions = self.needs_cable_positions(&model);
        if !positions && self.missing_nics().is_none() {
            return Ok(model);
        }
        let mut stored = StoredModel::new(model)?;
        if positions {
            stored.bindings = bindings.clone();
        }
        stored.graph = crate::term_graph::derive::derive(&stored)?;
        Ok(self.check_placed_endpoints(stored, positions)?.model)
    }

    /// Exact objective rank vector in the authored device order.
    pub fn device_preference_ranks(&self) -> Vec<u64> {
        self.device_preference_assessments.ranks()
    }

    /// The selected device and its clause origins without expanding every placement.
    pub fn device_preference_classes(
        &self,
        cx: &BuildCx<'_>,
        constraints: &fabric_verilog::constraints::Evaluated,
    ) -> Result<Vec<crate::verilog_devices::DevicePreferenceClass>> {
        if matches!(&self.device_preference_assessments, crate::verilog_devices::Choices::Scoped(ranks) if !ranks.is_empty())
        {
            let fold = crate::verilog_devices::scoped::fold_source(cx, constraints)?
                .context("missing scoped device preference evidence")?;
            Ok(fold.into_classes())
        } else {
            Ok(Vec::new())
        }
    }

    /// Export the same computed budgets, domain proofs and ranks to either snapshot writer.
    pub fn assessment_facts(
        &self,
        cx: &BuildCx<'_>,
        model: &fabric_model::normalized::Model,
        evaluated: &fabric_verilog::constraints::Evaluated,
    ) -> Result<(
        std::collections::BTreeMap<String, serde_json::Value>,
        crate::term_graph::TermGraphs,
    )> {
        let mut design = Default::default();
        let mut terms = Default::default();
        self.write_assessments(
            model.root,
            crate::model_store::TermStorageLayout::CURRENT,
            &mut design,
            &mut terms,
        )?;
        if let Some(wiring) = &self.wiring_hop_capture {
            super::scoped::fixed_port_aliases::write_wiring(cx, model, &mut terms, wiring)?;
        }
        super::scoped::hierarchy_clauses::write(cx, evaluated, model, &mut terms)?;
        super::domains::named_capture::write(cx, evaluated, &mut terms)?;
        super::domains::cell_capture::write(cx, evaluated, &mut terms)?;
        for term in cx.ids().keys() {
            let class = cx.internal_class(term);
            if cx.class_terms(class)[0] != term {
                continue;
            }
            if let Some(bindings) = crate::build::services::class_bindings(cx, class)? {
                let first = cx.class_terms(class)[0];
                terms.set_term_fact(
                    i64::from(first.0),
                    "service_bindings",
                    crate::model_store::json_text(&serde_json::to_value(&bindings)?)?,
                );
            }
        }
        Ok((design, terms))
    }

    fn write_assessments(
        &self,
        root: fabric_model::normalized::TermKey,
        layout: crate::model_store::TermStorageLayout,
        producer: &mut std::collections::BTreeMap<String, serde_json::Value>,
        graph: &mut crate::term_graph::TermGraphs,
    ) -> Result<()> {
        // What `inspect` and `validate` show of the optical budget (agent CLI guide): one row per
        // path class, never per link, so its size follows the design's classes (RT-ARCH-833 5d).
        producer.insert(
            crate::model_store::OPTICAL_BUDGETS_FACT.to_owned(),
            serde_json::to_value(&self.optical_budgets)?,
        );
        // The latency bounds of the domains the design bounds, folded per term (RT-ARCH-1007), with
        // the findings of a warn build as their messages.
        if let Some(latency) = &self.latency_bounds {
            producer.insert(
                crate::model_store::LATENCY_BOUNDS_FACT.to_owned(),
                serde_json::to_value(latency)?,
            );
            if layout.latency_bounds {
                write_latency_bound_facts(graph, latency, &self.latency_bound_contexts)?;
            }
        }
        if layout.hop_bounds {
            self.hop_bounds
                .write_to_layout(graph, layout.sparse_hop_members)?;
        }
        if let Some(wiring) = &self.wiring_hop_capture {
            graph.set_term_fact(
                i64::from(root.0),
                crate::verilog_wiring::HOP_CAPTURE_FACT,
                serde_json::to_string(&serde_json::to_value(wiring)?)?,
            );
        }
        if layout.bandwidth_constraints {
            self.bandwidth_facts.write_to(graph)?;
        }
        if !self.power_budgets.is_empty() {
            producer.insert(
                "power_budgets".to_owned(),
                serde_json::json!({"hierarchy": {}, "assessments": self.power_budgets}),
            );
            if layout.power_budget_membership {
                producer.insert(
                    super::power_membership::FACT.to_owned(),
                    serde_json::to_value(&self.power_budget_membership)?,
                );
            }
            if layout.power_budget_policy {
                producer.insert(
                    super::power_membership::POLICY_FACT.to_owned(),
                    serde_json::to_value(&self.power_budget_membership.policies)?,
                );
            }
        }
        if let Some(isolation) = &self.isolation_constraints {
            producer.insert(
                "isolation_encoding".to_owned(),
                serde_json::to_value(fabric_model::isolation::ISOLATION_FINDINGS_ENCODING)?,
            );
            producer.insert(
                "isolation_constraints".to_owned(),
                if isolation.contracts.is_empty() {
                    // Keep the existing encoding of wiring-only workspaces.
                    serde_json::json!({"findings": isolation.findings})
                } else {
                    serde_json::to_value(isolation)?
                },
            );
        }
        if let crate::verilog_devices::Choices::Absolute(rows) = &self.device_preference_assessments
        {
            if !rows.is_empty() {
                producer.insert(
                    "device_preference_assessments".to_owned(),
                    serde_json::to_value(rows)?,
                );
            }
        }
        Ok(())
    }

    pub fn retained_constraints(
        &self,
        captured_constraints: bool,
    ) -> Option<&fabric_verilog::constraints::ConstraintSet> {
        self.isolation_declarations
            .as_ref()
            .filter(|declarations| {
                captured_constraints
                    || !crate::verilog_isolation::contract_domains(declarations).is_empty()
            })
            .or(self.device_declarations.as_ref())
    }
}

/// The facts of the producer a writer reads beside the model.
#[derive(Debug, Clone)]
pub struct ProducerFacts {
    /// The inputs with project-relative labels.
    pub evidence: Evidence,
    pub mode: ConstraintMode,
    /// The disclosures accepted by the producer and stored with the model.
    pub disclosures: ProducerDisclosures,
    /// One outcome per authored parameter assignment and the selected assignment (RT-ARCH-1017).
    /// A single assignment may have an implicit resolution. A fixed stock rank sequence is
    /// served on demand from the stored model, leaving this field empty.
    pub resolution: Option<crate::verilog_resolution::ResolutionEvidence>,
}

/// Record script targets and source locations in their authored blocks before installation
/// choices or placement-specific properties specialize the design.
pub fn authored_clauses(
    cx: &BuildCx<'_>,
    evaluated: &fabric_verilog::constraints::Evaluated,
) -> Result<Vec<serde_json::Value>> {
    let mut clauses = Vec::new();
    for item in &evaluated.root.obligations {
        clauses.push(authored_clause(
            &cx.design().top,
            &item.target,
            item.property,
            &item.value,
            &item.origins,
            &[],
        )?);
    }
    for entry in &evaluated.scoped {
        let item = &entry.obligation;
        let owner = fabric_model::normalized::TermKey(entry.term);
        clauses.push(authored_clause(
            cx.ids().name(owner),
            &item.target.text(),
            item.property,
            &item.value,
            &item.origins,
            &entry.value_sets,
        )?);
    }
    Ok(clauses)
}

/// The public projection of one evaluated clause. Its owner, target, set references
/// and origin travel together, including when replaying an installation without sources.
pub(crate) fn authored_clause(
    owner: &str,
    target: &str,
    property: fabric_verilog::constraints::ConstraintProperty,
    value: &fabric_verilog::constraints::ConstraintValue,
    origins: &[fabric_verilog::constraints::ConstraintOrigin],
    sets: &[fabric_verilog::constraints::SetRef],
) -> Result<serde_json::Value> {
    let origin = origins.first().context("constraint has no origin")?;
    Ok(
        serde_json::json!({"owner":owner, "target":target, "rule":property.name(),
        "value":value, "location":origin.to_string(), "sets":sets.iter().map(|s| s.marker()).collect::<Vec<_>>()}),
    )
}

/// Structural inputs after installation choices have specialized their owning modules.
#[derive(Debug, Clone)]
pub struct ResolvedStructure {
    pub authored_clauses: Vec<serde_json::Value>,
    pub blocks: fabric_verilog::elaborate::BlockDesign,
    pub constraints: fabric_verilog::constraints::Evaluated,
    /// Operating modes selected for specialized cable definitions by this installation.
    pub cable_modes: std::collections::BTreeMap<String, String>,
    pub pools: std::collections::BTreeMap<String, std::collections::BTreeMap<String, Vec<String>>>,
}

/// Evidence for projects using only relative source paths.
pub fn relative_evidence(root: &Path, evidence: &Evidence) -> Result<Evidence> {
    label_evidence(evidence, |path| {
        fabric_verilog::project::project_relative(root, path)
    })
}

/// Project-local files stay relative. Shared inputs keep their bundled names.
pub(crate) fn project_evidence(project: &Project, evidence: &Evidence) -> Result<Evidence> {
    let labels = project.source_labels()?;
    label_evidence(evidence, |path| labels.label(path))
}

fn label_evidence(
    evidence: &Evidence,
    label: impl Fn(&Path) -> Option<String>,
) -> Result<Evidence> {
    let mut evidence = evidence.clone();
    for input in &mut evidence.inputs {
        input.path = label(&input.path)
            .context("captured input cannot be represented as a project-relative path")?
            .into();
    }
    Ok(evidence)
}

/// `model` with every cell origin (`path:range`) made project-relative:
/// the stored model is a function of the design, not of the directory it sits in. The
/// block tree keeps its absolute paths, which the checks above read against the captured inputs.
pub fn portable_cells(
    root: &Path,
    mut model: fabric_model::normalized::Model,
) -> Result<fabric_model::normalized::Model> {
    let mut documents: std::collections::HashMap<String, String> = Default::default();
    for cell in model.cells.values_mut().flatten() {
        let (document, range) = cell
            .source
            .rsplit_once(':')
            .context("cell source has no location range")?;
        if !documents.contains_key(document) {
            let relative = fabric_verilog::project::project_relative(root, Path::new(document))
                .context("cell source cannot be represented as a project-relative path")?;
            documents.insert(document.to_owned(), relative);
        }
        cell.source = format!("{}:{range}", documents[document]);
    }
    Ok(model)
}

/// One source artifact per input, in the order of the list. The kind is the manifest list that
/// names the file: "specification", "constraint", "manifest" for `design.json`, else "source".
pub fn sources(project: &Project, absolute: &Evidence, relative: &Evidence) -> Vec<SourceArtifact> {
    let canonical = |path: Option<PathBuf>| path.and_then(|p| p.canonicalize().ok());
    let specifications: Vec<_> = project
        .manifest
        .specifications
        .iter()
        .map(|name| {
            canonical(fabric_verilog::project::declared_path(&project.root, name, true).ok())
        })
        .collect();
    let constraints: Vec<_> = project
        .manifest
        .constraints
        .iter()
        .map(|name| canonical(Some(project.root.join(name))))
        .collect();
    let manifest = canonical(Some(project.manifest_path.clone()));
    absolute
        .inputs
        .iter()
        .zip(&relative.inputs)
        .map(|(input, label)| {
            let path = canonical(Some(input.path.clone()));
            let kind = if path.is_some() && path == manifest {
                "manifest"
            } else if path.is_some() && specifications.contains(&path) {
                "specification"
            } else if path.is_some() && constraints.contains(&path) {
                "constraint"
            } else {
                "source"
            };
            SourceArtifact {
                path: label.path.to_string_lossy().into_owned(),
                sha256: input.sha256.clone(),
                kind: kind.to_owned(),
            }
        })
        .collect()
}

/// The bindings the term track holds, in the encoding of the flat persisted model: the
/// specification of every term that has one (`component_specifications` of the flat payload), its
/// complete binding (`component_bindings`) and the binding id of each term. The flat `components`
/// (path to binding id) is the term's id at every cell that places it; a reader expands it
/// ([`crate::model_store::StoredModel::flat_view`]). The flat encoder binds once per module type
/// and so does `Bound` per term; both go through [`crate::verilog_persistence::ComponentTables`].
pub fn term_bindings(cx: &BuildCx<'_>) -> Result<TermBindings> {
    let mut held = Vec::new();
    for term in cx.ids().keys() {
        let bound = cx.get::<super::parts::Bound>(term)?;
        if super::parts::bound_of(&bound).is_some() {
            held.push((term, bound));
        }
    }
    let mut tables = crate::verilog_persistence::ComponentTables::default();
    let mut terms = std::collections::BTreeMap::new();
    for (term, bound) in &held {
        let bound = super::parts::bound_of(bound).expect("held when bound");
        let id = tables.add(cx.ids().name(*term), bound)?;
        terms.insert(*term, id);
    }
    let (specifications, bindings) = tables.into_values()?;
    let table = |value: serde_json::Value| match value {
        serde_json::Value::Object(map) => map.into_iter().collect(),
        _ => unreachable!("a table serializes as an object"),
    };
    Ok(TermBindings {
        specifications: table(specifications),
        bindings: table(bindings),
        terms,
    })
}

fn write_latency_bound_facts(
    graph: &mut crate::term_graph::TermGraphs,
    latency: &fabric_model::latency::LatencyBounds,
    contexts: &[super::domains::BoundContext],
) -> Result<()> {
    anyhow::ensure!(
        latency.domains.len() == contexts.len(),
        "each latency result must have a declaring term"
    );
    let mut by_term = std::collections::BTreeMap::<_, Vec<_>>::new();
    for (context, domain) in contexts.iter().zip(&latency.domains) {
        by_term.entry(context.owner).or_default().push(domain);
    }
    for (term, domains) in by_term {
        let report = serde_json::json!({"constraints": latency.constraints, "domains": domains});
        graph.set_term_fact(
            term.0.into(),
            crate::model_store::LATENCY_BOUNDS_FACT,
            crate::model_store::json_text(&report)?,
        );
    }
    Ok(())
}
