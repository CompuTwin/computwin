//! Incremental reconciliation (RT-ARCH-756).
//!
//! [`IncrementalReconcile`] keeps the per-key outcome of a reconciliation and
//! re-evaluates only the canonical keys a caller reports as touched, plus the
//! keys whose staleness can change by `as_of` without any edit. Every key is
//! evaluated by the same per-key code as [`crate::reconcile_at`], so
//! [`IncrementalReconcile::plan`] equals `reconcile_at` over the same
//! observed topology and instant whenever every edited key was reported.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use chrono::{DateTime, Utc};
use fabric_model::FabricDef;

use crate::{
    canonical_link_key, evaluate_key, stale_threshold, DesiredEntry, Diff, DiffSummary, KeyOutcome,
    Lens, LinkKey, ObservedLink, ObservedTopology, ReconcileLinkScope, ReconcileOptions,
    ReconcilePlan,
};

/// Reconciliation state that is refreshed per touched key.
#[derive(Debug, Clone)]
pub struct IncrementalReconcile {
    lens: Lens,
    stale_threshold: Option<chrono::Duration>,
    /// Declared NVLink terminals excluded by [`ReconcileLinkScope::ExternalOnly`];
    /// empty for [`ReconcileLinkScope::All`].
    nvlink_terminals: HashSet<String>,
    /// Desired entries per canonical key, in connection order.
    desired: BTreeMap<LinkKey, Vec<DesiredEntry>>,
    /// Outcome of every key with a desired entry or an observed link.
    outcomes: BTreeMap<LinkKey, KeyOutcome>,
    /// Keys whose outcome can change at `as_of >= instant` without an edit.
    deadlines: BTreeSet<(DateTime<Utc>, LinkKey)>,
    summary: DiffSummary,
    evaluated_keys: u64,
}

impl IncrementalReconcile {
    /// Reconcile every key of `desired` and `observed` at `as_of`.
    pub fn new(
        desired: &FabricDef,
        observed: &ObservedTopology,
        options: &ReconcileOptions,
        link_scope: ReconcileLinkScope,
        as_of: DateTime<Utc>,
    ) -> Self {
        let nvlink_terminals = match link_scope {
            ReconcileLinkScope::ExternalOnly => desired
                .nvlink_port_path_iter()
                .map(str::to_string)
                .collect(),
            ReconcileLinkScope::All => HashSet::new(),
        };
        let mut state = Self {
            lens: options.lens,
            stale_threshold: stale_threshold(options),
            nvlink_terminals,
            desired: BTreeMap::new(),
            outcomes: BTreeMap::new(),
            deadlines: BTreeSet::new(),
            summary: DiffSummary::default(),
            evaluated_keys: 0,
        };
        for conn in &desired.connections {
            if state.is_nvlink_link(&conn.src_path, &conn.dst_path) {
                continue;
            }
            state
                .desired
                .entry(canonical_link_key(&conn.src_path, &conn.dst_path))
                .or_default()
                .push(DesiredEntry::of(conn));
        }
        let mut all: BTreeSet<LinkKey> = state.desired.keys().cloned().collect();
        all.extend(
            observed
                .links
                .iter()
                .filter(|link| !state.is_nvlink_link(&link.src_port, &link.dst_port))
                .map(ObservedLink::canonical_key),
        );
        state.evaluate(observed, &all, as_of);
        state
    }

    fn is_nvlink_link(&self, a: &str, b: &str) -> bool {
        self.nvlink_terminals.contains(a) && self.nvlink_terminals.contains(b)
    }

    /// Re-evaluate the `touched` keys and every key due by `as_of`, and
    /// return the diffs of the re-evaluated keys in the order of the plan, described
    /// exactly as in [`Self::plan`] (including the related-swap notes, which
    /// can name diffs of keys that were not re-evaluated). `observed` is
    /// scanned once, and only when some key is re-evaluated.
    pub fn refresh(
        &mut self,
        observed: &ObservedTopology,
        touched: &BTreeSet<LinkKey>,
        as_of: DateTime<Utc>,
    ) -> Vec<Diff> {
        let mut keys = touched.clone();
        while let Some((at, _)) = self.deadlines.first() {
            if *at > as_of {
                break;
            }
            let (_, key) = self.deadlines.pop_first().expect("first deadline");
            keys.insert(key);
        }
        self.evaluate(observed, &keys, as_of);
        self.described_diffs(&keys)
    }

    /// The diffs of `keys` in the order of the plan, with the related notes computed over
    /// every key's diffs, as [`Self::plan`] computes them.
    fn described_diffs(&self, keys: &BTreeSet<LinkKey>) -> Vec<Diff> {
        let mut all = Vec::new();
        let mut wanted = Vec::new();
        for (key, outcome) in &self.outcomes {
            let selected = keys.contains(key);
            for diff in &outcome.diffs {
                if selected {
                    wanted.push(all.len());
                }
                all.push(diff);
            }
        }
        if wanted.is_empty() {
            return Vec::new();
        }
        let mut notes = crate::related_port_notes(&all).into_iter().peekable();
        let mut diffs: Vec<Diff> = wanted
            .into_iter()
            .map(|index| {
                let mut diff = all[index].clone();
                while notes.next_if(|(noted, _)| *noted < index).is_some() {}
                if let Some((_, note)) = notes.next_if(|(noted, _)| *noted == index) {
                    crate::append_related_note(&mut diff, note);
                }
                diff
            })
            .collect();
        crate::order_diffs(&mut diffs, &|a, b| self.owner_of(a, b));
        diffs
    }

    /// The cable that owns the desired link `a`, `b`, for the order of the diffs.
    fn owner_of(&self, a: &str, b: &str) -> Option<String> {
        self.desired
            .get(&crate::canonical_link_key(a, b))
            .and_then(|entries| entries.first())
            .and_then(|entry| entry.owner.clone())
    }

    fn evaluate(
        &mut self,
        observed: &ObservedTopology,
        keys: &BTreeSet<LinkKey>,
        as_of: DateTime<Utc>,
    ) {
        if keys.is_empty() {
            return;
        }
        let mut links: BTreeMap<&LinkKey, Vec<&ObservedLink>> = BTreeMap::new();
        for link in &observed.links {
            if self.is_nvlink_link(&link.src_port, &link.dst_port) {
                continue;
            }
            let key = link.canonical_key();
            if let Some(key) = keys.get(&key) {
                links.entry(key).or_default().push(link);
            }
        }
        for key in keys {
            if let Some(previous) = self.outcomes.remove(key) {
                self.retract(key, &previous);
            }
            let desired = self.desired.get(key).map_or(&[][..], Vec::as_slice);
            let observed = links.get(key).map_or(&[][..], Vec::as_slice);
            if desired.is_empty() && observed.is_empty() {
                continue;
            }
            let outcome = evaluate_key(desired, observed, self.lens, as_of, self.stale_threshold);
            self.evaluated_keys += 1;
            self.admit(key, &outcome);
            self.outcomes.insert(key.clone(), outcome);
        }
    }

    fn admit(&mut self, key: &LinkKey, outcome: &KeyOutcome) {
        self.apply(outcome, |total, n| *total += n);
        if let Some(at) = outcome.due_at {
            self.deadlines.insert((at, key.clone()));
        }
    }

    fn retract(&mut self, key: &LinkKey, outcome: &KeyOutcome) {
        self.apply(outcome, |total, n| *total -= n);
        if let Some(at) = outcome.due_at {
            self.deadlines.remove(&(at, key.clone()));
        }
    }

    fn apply(&mut self, outcome: &KeyOutcome, op: impl Fn(&mut usize, usize)) {
        let count = |pred: fn(&Diff) -> bool| outcome.diffs.iter().filter(|d| pred(d)).count();
        let summary = &mut self.summary;
        op(
            &mut summary.missing,
            count(|d| matches!(d, Diff::Missing { .. })),
        );
        op(
            &mut summary.unexpected,
            count(|d| matches!(d, Diff::Unexpected { .. })),
        );
        op(
            &mut summary.conflicts,
            count(|d| matches!(d, Diff::Conflict { .. })),
        );
        op(
            &mut summary.stale,
            count(|d| matches!(d, Diff::Stale { .. })),
        );
        op(&mut summary.matched, outcome.matched);
        op(&mut summary.total_desired, outcome.desired);
        op(&mut summary.total_observed, outcome.observed);
    }

    /// Running totals over every key.
    pub fn summary(&self) -> &DiffSummary {
        &self.summary
    }

    /// The full plan as of the last refresh, stamped `as_of`.
    pub fn plan(&self, as_of: DateTime<Utc>) -> ReconcilePlan {
        let mut diffs: Vec<Diff> = self
            .outcomes
            .values()
            .flat_map(|outcome| outcome.diffs.iter().cloned())
            .collect();
        crate::relate_shared_port_diffs(&mut diffs);
        crate::order_diffs(&mut diffs, &|a, b| self.owner_of(a, b));
        ReconcilePlan {
            generated_at: as_of,
            lens: self.lens,
            diffs,
            summary: self.summary.clone(),
        }
    }

    /// Number of per-key evaluations performed so far.
    pub fn evaluated_keys(&self) -> u64 {
        self.evaluated_keys
    }
}
