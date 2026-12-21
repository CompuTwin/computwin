use super::*;

pub(crate) fn cmd_plan(
    workspace_path: &PathBuf,
    lens_str: &str,
    stale_days: u64,
    approve: bool,
) -> Result<()> {
    info!("Generating reconciliation plan for {:?}", workspace_path);
    let start = Instant::now();

    let lens = Lens::from_str(lens_str).ok_or_else(|| {
        anyhow::anyhow!(
            "Invalid lens: '{}'. Use: observed-only, mixed, or desired-only",
            lens_str
        )
    })?;

    let mut ws = Workspace::open(workspace_path).context("Failed to open workspace")?;

    let policy = fabric_reconcile::receipt::ReconcilePolicy {
        lens,
        link_scope: fabric_reconcile::ReconcileLinkScope::ExternalOnly,
        stale_days,
    };
    let mut document = ws
        .mint_plan_now(policy)
        .context("Failed to reconcile validated workspace inputs")?;
    if approve {
        // Approval is recorded at the plan's own evaluation instant.
        let at = document.receipt().evidence_policy.evaluated_at;
        document = document.approve(&current_user(), at)?;
    }
    let plan = document.plan().clone();

    // Print the plan
    println!("{}", plan);
    println!(
        "  Approval: {}",
        if approve {
            "approved for operational egress"
        } else {
            "pending (rerun with --approve to allow apply/work orders)"
        }
    );
    print_change_aware_drift_summary(&ws, &plan)?;

    // Save to workspace
    let plan_path = ws.save_plan(&document).context("Failed to save plan")?;

    ws.append_audit(fabric_workspace::AuditEntry::now(
        fabric_workspace::AuditAction::PlanGenerated {
            missing: plan.summary.missing,
            unexpected: plan.summary.unexpected,
            conflicts: plan.summary.conflicts,
        },
        format!(
            "Plan: {} matched, {} missing, {} unexpected, {} conflicts, {} stale",
            plan.summary.matched,
            plan.summary.missing,
            plan.summary.unexpected,
            plan.summary.conflicts,
            plan.summary.stale,
        ),
    ))?;

    println!(
        "Plan saved to {:?} in {:.2}s",
        plan_path,
        start.elapsed().as_secs_f64()
    );

    Ok(())
}

fn current_user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "unknown".into())
}

pub(crate) fn print_change_aware_drift_summary(
    ws: &Workspace,
    plan: &fabric_reconcile::ReconcilePlan,
) -> Result<()> {
    let Some(planned) = change_aware_drift_classification(ws, plan)? else {
        return Ok(());
    };
    let (confirmed, unexpected) = change_aware_drift_summary_counts(plan, &planned.classification);
    let confirmed_total: u128 = confirmed.iter().sum();
    let unexpected_total: u128 = unexpected.iter().sum();
    if confirmed_total == 0 && unexpected_total == 0 {
        return Ok(());
    }

    println!();
    println!(
        "Change-aware drift: {} confirmed by HEAD-desired change {}, {} unexpected",
        confirmed_total, planned.change_id, unexpected_total
    );
    for (label, [appeared, resolved, persisting]) in
        [("Confirmed", confirmed), ("Unexpected", unexpected)]
    {
        if appeared != 0 || resolved != 0 || persisting != 0 {
            println!(
                "  {label}: {appeared} appeared, {resolved} resolved, {persisting} persisting"
            );
        }
    }
    Ok(())
}

fn change_aware_drift_summary_counts(
    plan: &fabric_reconcile::ReconcilePlan,
    classified: &fabric_reconcile::delta::DriftLifecycleClassification,
) -> ([u128; 3], [u128; 3]) {
    let multiplicities: std::collections::BTreeMap<_, _> = plan
        .diffs
        .iter()
        .filter_map(|diff| {
            diff.run().map(|run| {
                (
                    fabric_reconcile::delta::drift_key(diff),
                    u128::from(run.count),
                )
            })
        })
        .collect();
    let counts = |bucket: &fabric_reconcile::delta::DriftLifecycleDelta| {
        [&bucket.appeared, &bucket.resolved, &bucket.persisting].map(|keys| {
            keys.iter()
                .map(|key| multiplicities.get(key).copied().unwrap_or(1))
                .sum::<u128>()
        })
    };
    (
        counts(&classified.confirmed),
        counts(&classified.unexpected),
    )
}

/// The HEAD-desired change and the plan drift classified against its
/// expected delta; `None` when the workspace has no HEAD-desired change. Work
/// orders print the change id on the rows it explains (RT-ARCH-767).
pub(crate) fn change_aware_drift_classification(
    ws: &Workspace,
    plan: &fabric_reconcile::ReconcilePlan,
) -> Result<Option<fabric_artifacts::PlannedChangeClassification>> {
    use fabric_workspace::timeline::{change, TimelineRef, TimelineStore};

    // Classification only reads the timeline; it never creates one
    // (RT-ARCH-771).
    let store = TimelineStore::read_only(&ws.root);
    change::validate_desired_append(&store)
        .context("Failed to validate drift timeline before classifying reconciliation drift")?;
    if !store.refs()?.contains_key("HEAD-desired") {
        return Ok(None);
    }
    let TimelineRef::Change(head) = change::resolve_ref(&store, "HEAD-desired")? else {
        anyhow::bail!("HEAD-desired does not point to a desired-state change");
    };
    let mut expected = change::load_expected_delta(&store, &head)
        .context("Failed to load the desired HEAD expected delta")?;
    if !expected.runs_removed.is_empty() && plan.summary.unexpected > 0 {
        let prior = store.get_blob(&head.base_state)?;
        let prior = fabric_workspace::timeline::canonical::decode_desired_snapshot(&prior)
            .context("Decode the prior desired state for planned removals")?;
        let prior = prior
            .state()
            .term_model()
            .context("Removed term runs require a prior desired term model")?;
        let resolver = crate::term_resolver::resolver(prior.facts())?;
        expected
            .links_removed
            .extend(fabric_reconcile::term_plan::observed_removals(
                resolver.as_ref(),
                &plan.diffs,
                &expected.runs_removed,
            )?);
    }

    Ok(Some(fabric_artifacts::PlannedChangeClassification {
        classification: fabric_artifacts::classify_plan_drift_against_expected(
            plan,
            &expected,
            head.scope.as_deref(),
        ),
        change_id: head.id,
        expected: Some((expected, head.scope)),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_artifacts::classify_plan_drift_against_expected;
    use fabric_reconcile::{
        delta::{LinkRun, StructuralDelta},
        Diff, DiffSummary, Evidence, Lens, ReconcilePlan,
    };

    #[test]
    fn change_aware_drift_summary_weights_conflict_and_unexpected_runs() {
        let mk_run = |row: &str, count: u64| LinkRun {
            term: "rack".into(),
            row: row.into(),
            context: vec!["racks[0]".into()],
            count,
        };
        let removed_run = mk_run("rem_cable", 3);
        let changed_run = mk_run("chg_cable", 4);
        let unrelated_run = mk_run("other_cable", 5);
        let expected = StructuralDelta {
            runs_removed: vec![removed_run.clone()],
            runs_changed: vec![changed_run.clone()],
            ..Default::default()
        };
        let evidence = Evidence::import_now("test");
        let diffs = vec![
            Diff::Unexpected {
                description: "unexpected".into(),
                observed_src: "racks[0]/s0/nic1".into(),
                observed_dst: "racks[0]/tor/p1".into(),
                cable_id: None,
                evidence: evidence.clone(),
                related: Vec::new(),
                run: Some(removed_run),
            },
            Diff::Conflict {
                description: "planned conflict".into(),
                desired_src: "racks[0]/s0/nic2".into(),
                desired_dst: "racks[0]/tor/p2".into(),
                field: "length_m".into(),
                desired_value: "2.00".into(),
                observed_value: "1.00".into(),
                evidence: evidence.clone(),
                run: Some(changed_run),
            },
            Diff::Conflict {
                description: "unplanned conflict".into(),
                desired_src: "racks[0]/s0/nic3".into(),
                desired_dst: "racks[0]/tor/p3".into(),
                field: "length_m".into(),
                desired_value: "2.00".into(),
                observed_value: "1.00".into(),
                evidence: evidence.clone(),
                run: Some(unrelated_run),
            },
        ];
        let plan = ReconcilePlan {
            generated_at: evidence.last_seen,
            lens: Lens::DesiredOnly,
            summary: DiffSummary {
                unexpected: 3,
                conflicts: 9,
                ..Default::default()
            },
            diffs,
        };
        let classified = classify_plan_drift_against_expected(&plan, &expected, None);
        let (confirmed, unexpected) = change_aware_drift_summary_counts(&plan, &classified);
        assert_eq!(confirmed, [7, 0, 0]);
        assert_eq!(unexpected, [5, 0, 0]);
    }
}
