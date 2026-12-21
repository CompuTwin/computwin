//! Consolidated integration tests (integration_7): one binary instead of 83.
//! Each former test file is a module, so test names are `<file>::<test>`.

#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/component_bindings.rs"]
mod component_bindings;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/fabric_analysis.rs"]
mod fabric_analysis;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/facility_source_oracle.rs"]
mod facility_source_oracle;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/fam5_graph.rs"]
mod fam5_graph;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/fam5_topologies.rs"]
mod fam5_topologies;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/installed_optics.rs"]
mod installed_optics;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/machines_analysis.rs"]
mod machines_analysis;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/source_port_directions.rs"]
mod source_port_directions;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/source_rack_placements.rs"]
mod source_rack_placements;

#[allow(dead_code)]
pub(crate) mod phys {
    use fabric_engine::model_store::{
        physical, FlatView, Seal, StoredModel, MODEL_FILE, SEAL_FILE,
    };
    use fabric_model::optical::ConstraintMode;
    use fabric_model::FabricDef;
    use fabric_verilog::specification::BoundSpecification;
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::Arc;

    pub type BoundMap = BTreeMap<String, Arc<BoundSpecification>>;

    pub struct PhysicalTestBuild {
        pub archive_dir: tempfile::TempDir,
        pub seal: Seal,
        pub checks: physical::SourceReport,
        pub stored: StoredModel,
        pub fabric: FabricDef,
        pub components: BoundMap,
        pub component_ids: BTreeMap<String, String>,
        pub component_bindings: BTreeMap<String, serde_json::Value>,
        pub component_specifications: BTreeMap<String, serde_json::Value>,
    }

    impl std::fmt::Debug for PhysicalTestBuild {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("PhysicalTestBuild")
                .field("seal", &self.seal)
                .finish_non_exhaustive()
        }
    }

    impl PhysicalTestBuild {
        pub fn reopen(&self) -> anyhow::Result<(StoredModel, FlatView)> {
            reopen_archive(self.archive_dir.path())
        }

        pub fn assert_round_trip(&self) {
            let (_stored, flat) = self.reopen().expect("physical archive must reopen");
            assert_eq!(
                serde_json::to_value(&flat.fabric).unwrap(),
                serde_json::to_value(&self.fabric).unwrap()
            );
        }

        pub fn clone_archive(&self) -> tempfile::TempDir {
            let copy = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(copy.path().join("trust")).unwrap();
            std::fs::copy(
                self.archive_dir.path().join(MODEL_FILE),
                copy.path().join(MODEL_FILE),
            )
            .unwrap();
            std::fs::copy(
                self.archive_dir.path().join(SEAL_FILE),
                copy.path().join(SEAL_FILE),
            )
            .unwrap();
            copy
        }

        pub fn producer_fact(&self, key: &str) -> Option<serde_json::Value> {
            fabric_engine::term_graph::producer_fact(&self.stored, key).unwrap()
        }

        pub fn resolution(&self) -> fabric_engine::verilog_resolution::ResolutionEvidence {
            self.producer_fact("resolution")
                .map(|v| serde_json::from_value(v).unwrap())
                .unwrap_or_default()
        }

        pub fn preference_assessments(
            &self,
        ) -> Vec<fabric_engine::verilog_constraints::PreferenceAssessment> {
            self.producer_fact("preference_assessments")
                .map(|v| serde_json::from_value(v).unwrap())
                .unwrap_or_default()
        }

        pub fn device_preference_assessments(
            &self,
        ) -> Vec<fabric_engine::verilog_devices::DevicePreferenceAssessment> {
            self.producer_fact("device_preference_assessments")
                .map(|v| serde_json::from_value(v).unwrap())
                .unwrap_or_default()
        }

        pub fn isolation_constraints(
            &self,
        ) -> fabric_engine::verilog_isolation::IsolationConstraints {
            self.producer_fact("isolation_constraints")
                .map(|v| serde_json::from_value(v).unwrap())
                .unwrap_or_default()
        }

        pub fn power_budgets(&self) -> fabric_engine::verilog_power::PowerBudgets {
            self.producer_fact("power_budgets")
                .map(|v| serde_json::from_value(v).unwrap())
                .unwrap_or_default()
        }

        pub fn hierarchy_context(&self) -> fabric_engine::verilog_placement::HierarchyContext {
            self.producer_fact("hierarchy_context")
                .map(|v| serde_json::from_value(v).unwrap())
                .expect("hierarchy_context producer fact")
        }

        pub fn link_configurations(
            &self,
        ) -> BTreeMap<String, fabric_engine::verilog_constraints::ConfiguredCable> {
            link_configurations_of(&self.stored)
        }

        pub fn constraints(&self) -> fabric_verilog::constraints::ConstraintSet {
            if let Some(v) = self.producer_fact("constraints") {
                return serde_json::from_value(v).unwrap();
            }
            if let Some(capture) = self.stored.producer.get("constraint_evaluation") {
                let mut cs: fabric_verilog::constraints::ConstraintSet =
                    serde_json::from_value(capture["root"].clone()).unwrap();
                let mut placements_by_term: BTreeMap<String, Vec<String>> = BTreeMap::new();
                fn walk_terms(
                    model: &fabric_model::normalized::Model,
                    term: fabric_model::normalized::TermKey,
                    prefix: &str,
                    out: &mut BTreeMap<String, Vec<String>>,
                ) {
                    out.entry(term.0.to_string())
                        .or_default()
                        .push(prefix.to_owned());
                    if let Some(base) = model.terms[&term].variant_of {
                        out.entry(base.0.to_string())
                            .or_default()
                            .push(prefix.to_owned());
                    }
                    for cell in model.cells_of(term) {
                        let path = if prefix.is_empty() {
                            cell.name.clone()
                        } else {
                            format!("{prefix}/{}", cell.name)
                        };
                        walk_terms(model, cell.child, &path, out);
                    }
                }
                walk_terms(
                    &self.stored.model,
                    self.stored.model.root,
                    "",
                    &mut placements_by_term,
                );
                if let Some(blocks) = capture.get("blocks").and_then(serde_json::Value::as_object) {
                    for (author, scope) in blocks {
                        let Some(paths) = placements_by_term.get(author) else {
                            continue;
                        };
                        let unique_paths: std::collections::BTreeSet<_> = paths.iter().collect();
                        if let Some(obs) = scope
                            .get("obligations")
                            .and_then(serde_json::Value::as_array)
                        {
                            for path in unique_paths {
                                for entry in obs {
                                    let mut clause: fabric_verilog::constraints::ConstraintObligation =
                                        serde_json::from_value(entry["obligation"].clone())
                                            .unwrap();
                                    if !path.is_empty() {
                                        clause.target = format!("{path}/{}", clause.target);
                                        clause.scope = Some(path.clone());
                                    }
                                    cs.obligations.push(clause);
                                }
                            }
                        }
                    }
                }
                return cs;
            }
            fabric_verilog::constraints::ConstraintSet {
                profile: String::new(),
                tcl_version: String::new(),
                source_documents: Default::default(),
                domains: Default::default(),
                planes: Default::default(),
                contracts: Default::default(),
                wiring_rules: Default::default(),
                obligations: Vec::new(),
            }
        }

        pub fn bandwidth_constraints(
            &self,
        ) -> fabric_engine::verilog_bandwidth::BandwidthConstraints {
            self.producer_fact("bandwidth_constraints")
                .map(|v| serde_json::from_value(v).unwrap())
                .unwrap_or_default()
        }

        pub fn hop_constraints(&self) -> fabric_engine::verilog_hops::HopConstraints {
            self.producer_fact("hop_constraints")
                .map(|v| serde_json::from_value(v).unwrap())
                .unwrap_or_default()
        }

        pub fn constrained_net_cables(
            &self,
        ) -> BTreeMap<String, std::collections::BTreeSet<String>> {
            let Some(cables) = self.producer_fact("constrained_net_cables") else {
                return BTreeMap::new();
            };
            if cables.get("root").is_none() && cables.get("blocks").is_none() {
                return serde_json::from_value(cables).unwrap_or_default();
            }
            let mut out: BTreeMap<String, std::collections::BTreeSet<String>> = cables
                .get("root")
                .and_then(|r| serde_json::from_value(r.clone()).ok())
                .unwrap_or_default();
            let mut placements_by_term: BTreeMap<String, Vec<String>> = BTreeMap::new();
            fn walk_terms(
                model: &fabric_model::normalized::Model,
                term: fabric_model::normalized::TermKey,
                prefix: &str,
                out: &mut BTreeMap<String, Vec<String>>,
            ) {
                out.entry(term.0.to_string())
                    .or_default()
                    .push(prefix.to_owned());
                if let Some(base) = model.terms[&term].variant_of {
                    out.entry(base.0.to_string())
                        .or_default()
                        .push(prefix.to_owned());
                }
                for cell in model.cells_of(term) {
                    let path = if prefix.is_empty() {
                        cell.name.clone()
                    } else {
                        format!("{prefix}/{}", cell.name)
                    };
                    walk_terms(model, cell.child, &path, out);
                }
            }
            walk_terms(
                &self.stored.model,
                self.stored.model.root,
                "",
                &mut placements_by_term,
            );
            if let Some(blocks) = cables.get("blocks").and_then(serde_json::Value::as_object) {
                for (term_id, block_nets) in blocks {
                    let Some(paths) = placements_by_term.get(term_id) else {
                        continue;
                    };
                    let Some(obj) = block_nets.as_object() else {
                        continue;
                    };
                    for path in paths.iter().collect::<std::collections::BTreeSet<_>>() {
                        for (net, ids) in obj {
                            let mapped: std::collections::BTreeSet<String> = ids
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(serde_json::Value::as_str)
                                .map(|id| {
                                    if path.is_empty() {
                                        id.to_owned()
                                    } else {
                                        format!("{path}/{id}")
                                    }
                                })
                                .collect();
                            let full_net = if path.is_empty() {
                                net.clone()
                            } else {
                                format!("{path}/{net}")
                            };
                            out.insert(full_net, mapped);
                        }
                    }
                }
            }
            out
        }

        pub fn link_requests(&self) -> fabric_engine::verilog_link_requests::LinkRequests {
            self.producer_fact("link_requests")
                .map(|v| serde_json::from_value(v).unwrap())
                .unwrap_or_default()
        }

        pub fn evidence(&self) -> fabric_verilog::elaborate::Evidence {
            self.producer_fact("evidence")
                .map(|v| serde_json::from_value(v).unwrap())
                .expect("evidence producer fact")
        }
    }

    pub fn build_with(entry: &Path, mode: ConstraintMode) -> anyhow::Result<PhysicalTestBuild> {
        let archive_dir = tempfile::tempdir()?;
        let built = physical::build_archive_with(
            entry,
            archive_dir.path(),
            mode,
            false,
            physical::ArchiveHooks {
                allow_failed_graph_checks: true,
                ..Default::default()
            },
        )?;
        let (seal, db) = physical::open_archive(archive_dir.path())?;
        assert_eq!(seal, built.seal);
        let replay = physical::replay_authored_clauses(&db)?;
        anyhow::ensure!(
            replay
                .unsupported_clauses
                .iter()
                .all(|c| c.rule != "RT_PHYSICAL_PORT"),
            "unexpected unsupported RT_PHYSICAL_PORT clause in authored replay"
        );
        let stored = physical::load_for_graph(&db)?;
        let flat = stored.flat_view()?;
        let mut by_id = BTreeMap::new();
        for id in flat.component_bindings.keys() {
            let bound = fabric_engine::verilog_persistence::bound_from_tables(
                &flat.component_specifications,
                &flat.component_bindings,
                id,
            )?;
            by_id.insert(id.clone(), Arc::new(bound));
        }
        let components = flat
            .components
            .iter()
            .map(|(path, id)| (path.clone(), Arc::clone(&by_id[id])))
            .collect();
        Ok(PhysicalTestBuild {
            archive_dir,
            seal,
            checks: built.checks,
            stored,
            fabric: flat.fabric,
            components,
            component_ids: flat.components,
            component_bindings: flat.component_bindings,
            component_specifications: flat.component_specifications,
        })
    }

    pub fn build(entry: &Path) -> anyhow::Result<PhysicalTestBuild> {
        build_with(entry, ConstraintMode::Strict)
    }

    pub fn build_stored_with(
        entry: &Path,
        mode: ConstraintMode,
        with_graph: bool,
    ) -> anyhow::Result<(tempfile::TempDir, physical::BuiltArchive, StoredModel)> {
        let archive_dir = tempfile::tempdir()?;
        let built = physical::build_archive_with(
            entry,
            archive_dir.path(),
            mode,
            false,
            physical::ArchiveHooks {
                allow_failed_graph_checks: true,
                ..Default::default()
            },
        )?;
        let (_seal, db) = physical::open_archive(archive_dir.path())?;
        let stored = if with_graph {
            physical::load_for_graph(&db)?
        } else {
            physical::load_primary(&db)?
        };
        Ok((archive_dir, built, stored))
    }

    pub fn build_stored(
        entry: &Path,
        with_graph: bool,
    ) -> anyhow::Result<(tempfile::TempDir, physical::BuiltArchive, StoredModel)> {
        build_stored_with(entry, ConstraintMode::Strict, with_graph)
    }

    pub fn link_configurations_of(
        stored: &StoredModel,
    ) -> BTreeMap<String, fabric_engine::verilog_constraints::ConfiguredCable> {
        use fabric_engine::verilog_constraints::ConfiguredCable;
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
        fn matches_coords(axes: &[u64], path: &[(i64, Vec<i64>)], suffix: &[u32]) -> bool {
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
        }

        let mut out = BTreeMap::new();
        let model = &stored.model;
        for (path, binding_id) in stored.component_tables().unwrap().components {
            let binding = &stored.bindings.bindings[&binding_id];
            let spec_id = binding["specification_id"].as_str().unwrap();
            let spec = &stored.bindings.specifications[spec_id];
            if spec["kind"].as_str() != Some("cable") {
                continue;
            }
            let Some(chain_indices) = model.chain_of_path(&path) else {
                continue;
            };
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
                .term_fact(i64::from(ty.0), physical::OPERATING_MODE)
                .or_else(|| {
                    stored
                        .graph
                        .term_fact(i64::from(base_ty.0), physical::OPERATING_MODE)
                })
                .and_then(|t| {
                    let v: serde_json::Value = serde_json::from_str(t).ok()?;
                    v.as_str()
                        .or_else(|| v.get("mode").and_then(serde_json::Value::as_str))
                        .map(str::to_owned)
                });
            let modes_obj = binding["modes"].as_object().unwrap();
            let single = (modes_obj.len() == 1).then(|| modes_obj.keys().next().unwrap().clone());
            let Some(mode) = found.or(fixed).or(single) else {
                continue;
            };
            let rate_bps = modes_obj.get(&mode).and_then(|m| m["rate_bps"].as_u64());
            let length_nm = model
                .rows
                .get(&RowKey {
                    term: ty,
                    table: Table::CableTypes,
                    key: String::new(),
                })
                .or_else(|| {
                    model.rows.get(&RowKey {
                        term: base_ty,
                        table: Table::CableTypes,
                        key: String::new(),
                    })
                })
                .and_then(|row| row["length_nm"].as_u64());
            out.insert(
                path,
                ConfiguredCable {
                    mode,
                    rate_bps,
                    length_nm,
                },
            );
        }
        out
    }

    pub fn reseal(archive: &Path) -> Seal {
        let seal = physical::seal(&archive.join(MODEL_FILE)).unwrap();
        std::fs::write(archive.join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
        seal
    }

    pub fn reopen_archive(dir: &Path) -> anyhow::Result<(StoredModel, FlatView)> {
        let (_seal, db) = physical::open_archive(dir)?;
        let replay = physical::replay_authored_clauses(&db)?;
        anyhow::ensure!(
            replay
                .unsupported_clauses
                .iter()
                .all(|c| c.rule != "RT_PHYSICAL_PORT"),
            "unexpected unsupported RT_PHYSICAL_PORT clause in authored replay"
        );
        let stored = physical::load_for_graph(&db)?;
        let _ =
            fabric_engine::model_store::SavedReportModel::from_physical(Arc::new(stored.clone()))?;
        let flat = stored.flat_view()?;
        Ok((stored, flat))
    }
}

mod analyze_oracles;
mod boards_power_terms;
mod connectivity_joint;
mod connectivity_summaries;
mod constraints_evaluated_once;
mod explicit_port_banks;
mod graph_lowering_boundary;
mod graph_lowering_parity;
mod hop_bounds_build_no_graphir;
mod internal_forwarding_not_physical;
mod isolation_reach_shares_adjacency;
mod local_graph_law;
mod logical_plane_ordinals;
mod lowering_prepares_topology_once;
mod lowering_scans_once;
mod native_logical_physical_projection;
mod native_physical_segment_failure;
mod pathway_router;
mod plane_resilience_oracle;
mod plane_resilience_repeated_terms;
mod plane_resilience_scale;
mod public_fixture_cardinality;
mod term_assembly_checks;
mod tier_labels_do_not_select_port_types;
mod tier_membership_examples;
mod verilog_aggregate_bandwidth;
mod verilog_assembly_parts;
mod verilog_authoring;
mod verilog_binary_cable_shuffle;
mod verilog_binding_anchor;
mod verilog_board_facts;
mod verilog_boundary_review;
mod verilog_breakouts;
mod verilog_cable_assemblies;
mod verilog_carrier_face;
mod verilog_chip_identities;
mod verilog_connectivity_identities;
mod verilog_constraint_net_projection;
mod verilog_constraints;
mod verilog_copper_harness;
mod verilog_custom_wiring;
mod verilog_cutsheet_onboarding_source;
mod verilog_datacenter;
mod verilog_designer_shuffle;
mod verilog_device_substitution;
mod verilog_diagnostic_persistence;
mod verilog_direct_lowering;
mod verilog_domain_isolation;
mod verilog_dragonfly_source;
mod verilog_edge_enterprise;
mod verilog_edge_enterprise_structures;
mod verilog_exact_lengths;
mod verilog_facility_bypass;
mod verilog_facility_evolution;
mod verilog_facility_ideal_weighted;
mod verilog_facility_mechanics;
mod verilog_facility_scopes;
mod verilog_fill_in_machines;
mod verilog_gb200_nvl72_aria_800g_pod_source;
mod verilog_hardware_reference;
mod verilog_hop_constraints;
mod verilog_instance_budget;
mod verilog_instance_constraints;
mod verilog_intent_negatives;
mod verilog_isolation_choice;
mod verilog_logical_plane_ordinals;
mod verilog_machine_envelope_sources;
mod verilog_mapping_confirmations;
mod verilog_meta_dsf;
mod verilog_minimal_structured_cabling;
mod verilog_minimum_rate;
mod verilog_mixed_port_optics;
mod verilog_multilane_harness;
mod verilog_network_domains;
mod verilog_numa_examples;
mod verilog_nvlink_asic_incidence;
mod verilog_onboarding;
mod verilog_onboarding_ai;
mod verilog_onboarding_elevation;
mod verilog_onboarding_panels;
mod verilog_opg256;
mod verilog_opg256_full_source;
mod verilog_panel_assembly_boundary;
mod verilog_panel_harness;
mod verilog_panels;
mod verilog_part_identity;
mod verilog_part_model;
mod verilog_persistence;
mod verilog_physical_routes;
mod verilog_plane_contracts;
mod verilog_port_capacity_partitions;
mod verilog_positions;
mod verilog_power_budgets;
mod verilog_procurement_failure;
mod verilog_progression;
mod verilog_rack_equipment;
mod verilog_ref_torus;
mod verilog_resolution;
mod verilog_resolver_prefers_clean;
mod verilog_rotation;
mod verilog_service_resources;
mod verilog_shuffle_composition;
mod verilog_shuffle_semantics;
mod verilog_top_tier_oversub;
mod verilog_topology_direction;
mod verilog_topology_scopes;
mod verilog_wiring_rules;
