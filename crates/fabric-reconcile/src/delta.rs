//! Node-to-node topology delta and drift-lifecycle classification.

use crate::{Diff, ReconcilePlan};
use fabric_model::{CableMedium, FabricDef, Length};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Canonical, order-normalized key for one link: the sorted endpoint pair.
pub type LinkKey = (String, String);

fn link_key(src_path: &str, dst_path: &str) -> LinkKey {
    if src_path <= dst_path {
        (src_path.to_string(), dst_path.to_string())
    } else {
        (dst_path.to_string(), src_path.to_string())
    }
}

/// A run of placements of one row of one term (RT-ARCH-1036): the term model reports a link that
/// repeats once, with the number of placements it holds in, where the flat model lists every one.
/// `context` is the chain of cell names, as `Store::resolve` spells them, from the root down to the
/// first placement the run covers (empty: from the first placement of the term); `count` is the
/// number of placements of `(term, row)` the run covers in depth-first placement order from there.
/// The term is its label, with `#n` for the nth term of that label.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LinkRun {
    pub term: String,
    pub row: String,
    pub context: Vec<String>,
    pub count: u64,
}

/// Structural difference between two same-kind states (desired↔desired or
/// observed↔observed), expressed over links.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StructuralDelta {
    /// Link keys present in `to` but not `from`.
    pub links_added: Vec<LinkKey>,
    /// Link keys present in `from` but not `to`.
    pub links_removed: Vec<LinkKey>,
    /// Link keys present in both but with differing attributes.
    pub links_changed: Vec<LinkKey>,
    /// The same three sets for two term models: runs, never one entry per placement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs_added: Vec<LinkRun>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs_removed: Vec<LinkRun>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs_changed: Vec<LinkRun>,
}

impl StructuralDelta {
    pub fn is_empty(&self) -> bool {
        self.links_added.is_empty()
            && self.links_removed.is_empty()
            && self.links_changed.is_empty()
            && self.runs_added.is_empty()
            && self.runs_removed.is_empty()
            && self.runs_changed.is_empty()
    }

    pub fn added_count(&self) -> usize {
        sum_link_and_run_counts(&self.links_added, &self.runs_added)
    }

    pub fn removed_count(&self) -> usize {
        sum_link_and_run_counts(&self.links_removed, &self.runs_removed)
    }

    pub fn changed_count(&self) -> usize {
        sum_link_and_run_counts(&self.links_changed, &self.runs_changed)
    }
}

fn sum_link_and_run_counts(links: &[LinkKey], runs: &[LinkRun]) -> usize {
    let mut total = links.len();
    for run in runs {
        let count = usize::try_from(run.count).unwrap_or(usize::MAX);
        total = total.saturating_add(count);
    }
    total
}

pub(crate) type LinkAttributes = (u16, Option<Length>, CableMedium);

pub(crate) fn structural_link_index(fabric: &FabricDef) -> BTreeMap<LinkKey, LinkAttributes> {
    fabric
        .connections
        .iter()
        .map(|c| {
            (
                link_key(&c.src_path, &c.dst_path),
                (c.positions, c.length_nm, c.medium),
            )
        })
        .collect()
}

/// Compare two `FabricDef`s structurally over their connection sets.
pub fn structural_delta(from: &FabricDef, to: &FabricDef) -> StructuralDelta {
    let a = structural_link_index(from);
    let b = structural_link_index(to);
    let mut d = StructuralDelta::default();
    for (k, av) in &a {
        match b.get(k) {
            None => d.links_removed.push(k.clone()),
            Some(bv) if bv != av => d.links_changed.push(k.clone()),
            Some(_) => {}
        }
    }
    for k in b.keys() {
        if !a.contains_key(k) {
            d.links_added.push(k.clone());
        }
    }
    d.links_added.sort();
    d.links_removed.sort();
    d.links_changed.sort();
    d
}

/// Record the connection keys added by the first desired revision of a historical fabric.
pub fn structural_delta_from_empty(to: &FabricDef) -> StructuralDelta {
    StructuralDelta {
        links_added: structural_link_index(to).into_keys().collect(),
        ..StructuralDelta::default()
    }
}

/// Stable identity for a drift item, derived purely from canonical content.
/// `(kind, normalized endpoint pair, discriminator)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DriftKey {
    pub kind: String,
    pub a: String,
    pub b: String,
    pub extra: String,
}

/// The start of `DriftKey::extra` for the drift of a run of placements (RT-ARCH-1036).
const RUN_PREFIX: &str = "run=";

/// The `(term, row)` a drift key of a run names.
fn run_of(key: &DriftKey) -> Option<(&str, &str)> {
    let rest = key.extra.strip_prefix(RUN_PREFIX)?;
    let mut parts = rest.split('|');
    Some((parts.next()?, parts.next()?))
}

fn run_extra(run: &LinkRun) -> String {
    format!(
        "{RUN_PREFIX}{}|{}|{}|{}",
        run.term,
        run.row,
        run.context.join("/"),
        run.count
    )
}

pub fn drift_key(diff: &Diff) -> DriftKey {
    let (kind, s, d, extra) = match diff {
        Diff::Missing {
            desired_src,
            desired_dst,
            run,
            ..
        } => (
            "missing",
            desired_src.as_str(),
            desired_dst.as_str(),
            // A run is told apart by its row and its placements, not by its first link alone.
            run.as_ref().map_or_else(String::new, run_extra),
        ),
        Diff::Unexpected {
            observed_src,
            observed_dst,
            run,
            ..
        } => (
            "unexpected",
            observed_src.as_str(),
            observed_dst.as_str(),
            run.as_ref().map_or_else(String::new, run_extra),
        ),
        Diff::Stale {
            observed_src,
            observed_dst,
            ..
        } => (
            "stale",
            observed_src.as_str(),
            observed_dst.as_str(),
            String::new(),
        ),
        Diff::Conflict {
            desired_src,
            desired_dst,
            field,
            run,
            ..
        } => (
            "conflict",
            desired_src.as_str(),
            desired_dst.as_str(),
            run.as_ref().map_or_else(
                || field.clone(),
                |run| format!("{}|{field}", run_extra(run)),
            ),
        ),
    };
    let (a, b) = if s <= d {
        (s.to_string(), d.to_string())
    } else {
        (d.to_string(), s.to_string())
    };
    DriftKey {
        kind: kind.to_string(),
        a,
        b,
        extra,
    }
}

/// Lifecycle delta between two reconciliation plans (the drift set at `from`
/// vs the drift set at `to`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DriftLifecycleDelta {
    /// Drift present at `to` but not `from`.
    pub appeared: Vec<DriftKey>,
    /// Drift present at `from` but not `to`.
    pub resolved: Vec<DriftKey>,
    /// Drift present in both.
    pub persisting: Vec<DriftKey>,
}

pub fn drift_lifecycle_delta(from: &ReconcilePlan, to: &ReconcilePlan) -> DriftLifecycleDelta {
    use std::collections::BTreeSet;
    let set = |p: &ReconcilePlan| -> BTreeSet<DriftKey> { p.diffs.iter().map(drift_key).collect() };
    let a = set(from);
    let b = set(to);
    let mut d = DriftLifecycleDelta::default();
    for k in &b {
        if a.contains(k) {
            d.persisting.push(k.clone());
        } else {
            d.appeared.push(k.clone());
        }
    }
    for k in &a {
        if !b.contains(k) {
            d.resolved.push(k.clone());
        }
    }
    d.appeared.sort();
    d.resolved.sort();
    d.persisting.sort();
    d
}

/// Drift lifecycle buckets split by whether they are explained by an expected
/// structural change.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DriftLifecycleClassification {
    /// Drift keys whose lifecycle is consistent with the expected structural delta.
    pub confirmed: DriftLifecycleDelta,
    /// Drift keys not explained by the expected structural delta or scope.
    pub unexpected: DriftLifecycleDelta,
}

/// Classify drift lifecycle keys against one expected structural change.
///
/// This is intentionally additive: callers that know about authored changes can
/// pass the stored `expected_delta` and optional scope, while existing
/// `TopologyDelta` serialization remains unchanged.
///
/// Scope matching is conservative and local to link identity. `None` or an empty
/// scope is global. Selectors containing `->` are treated as explicit unordered
/// link endpoint selectors; other selectors are matched case-insensitively
/// against either endpoint, with simple `*` wildcards and separator-insensitive
/// forms to cover common rack/tier/device/link substrings. This helper does not
/// implement the full CLI selector grammar.
pub fn classify_drift_lifecycle_against_expected(
    drift: &DriftLifecycleDelta,
    expected: &StructuralDelta,
    scope: Option<&str>,
) -> DriftLifecycleClassification {
    let mut out = DriftLifecycleClassification::default();
    partition_drift_bucket(
        &drift.appeared,
        DriftLifecycleBucket::Appeared,
        expected,
        scope,
        &mut out.confirmed.appeared,
        &mut out.unexpected.appeared,
    );
    partition_drift_bucket(
        &drift.resolved,
        DriftLifecycleBucket::Resolved,
        expected,
        scope,
        &mut out.confirmed.resolved,
        &mut out.unexpected.resolved,
    );
    partition_drift_bucket(
        &drift.persisting,
        DriftLifecycleBucket::Persisting,
        expected,
        scope,
        &mut out.confirmed.persisting,
        &mut out.unexpected.persisting,
    );
    sort_lifecycle(&mut out.confirmed);
    sort_lifecycle(&mut out.unexpected);
    out
}

/// Classify the optional drift section of a topology delta against one expected
/// structural change.
pub fn classify_topology_drift_against_expected(
    topology: &TopologyDelta,
    expected: &StructuralDelta,
    scope: Option<&str>,
) -> Option<DriftLifecycleClassification> {
    topology
        .drift
        .as_ref()
        .map(|drift| classify_drift_lifecycle_against_expected(drift, expected, scope))
}

#[derive(Debug, Clone, Copy)]
enum DriftLifecycleBucket {
    Appeared,
    Resolved,
    Persisting,
}

fn partition_drift_bucket(
    keys: &[DriftKey],
    bucket: DriftLifecycleBucket,
    expected: &StructuralDelta,
    scope: Option<&str>,
    confirmed: &mut Vec<DriftKey>,
    unexpected: &mut Vec<DriftKey>,
) {
    for key in keys {
        if drift_key_is_explained(key, bucket, expected, scope, None) {
            confirmed.push(key.clone());
        } else {
            unexpected.push(key.clone());
        }
    }
}

/// Whether an exact current drift key is explained by the desired change.
pub fn explains_current_drift(
    key: &DriftKey,
    expected: &StructuralDelta,
    scope: Option<&str>,
    run: &LinkRun,
) -> bool {
    drift_key_is_explained(
        key,
        DriftLifecycleBucket::Appeared,
        expected,
        scope,
        Some(run),
    )
}

fn drift_key_is_explained(
    key: &DriftKey,
    bucket: DriftLifecycleBucket,
    expected: &StructuralDelta,
    scope: Option<&str>,
    run: Option<&LinkRun>,
) -> bool {
    if !scope_matches_key(scope, key) {
        return false;
    }

    let in_runs = |runs: &[LinkRun]| {
        run.map(|run| (run.term.as_str(), run.row.as_str()))
            .or_else(|| run_of(key))
            .is_some_and(|(term, row)| runs.iter().any(|r| r.term == term && r.row == row))
    };
    let matches_added =
        link_list_contains_key(&expected.links_added, key) || in_runs(&expected.runs_added);
    let matches_removed =
        link_list_contains_key(&expected.links_removed, key) || in_runs(&expected.runs_removed);
    let matches_changed =
        link_list_contains_key(&expected.links_changed, key) || in_runs(&expected.runs_changed);

    match key.kind.as_str() {
        // A planned add can create/preserve a temporary "missing" drift and can
        // also explain that drift resolving once the physical link appears.
        "missing" => {
            matches_added
                || matches!(
                    bucket,
                    DriftLifecycleBucket::Resolved if matches_removed
                )
        }
        // A planned removal has the symmetric lifecycle for observed links that
        // still exist while the change is rolling out.
        "unexpected" => {
            matches_removed
                || matches!(
                    bucket,
                    DriftLifecycleBucket::Resolved if matches_added
                )
        }
        "conflict" => matches_changed,
        // Staleness is evidence age, not a structural change, so leave it
        // ticket-visible unless a later API adds explicit stale expectations.
        _ => false,
    }
}

fn link_list_contains_key(links: &[LinkKey], key: &DriftKey) -> bool {
    let key_link = normalized_link_key(&key.a, &key.b);
    links
        .iter()
        .any(|(a, b)| normalized_link_key(a, b) == key_link)
}

fn normalized_link_key(a: &str, b: &str) -> LinkKey {
    let a = normalize_endpoint(a);
    let b = normalize_endpoint(b);
    link_key(&a, &b)
}

/// Preserve an exact opaque endpoint identity for structural comparison.
pub fn normalize_endpoint(value: &str) -> String {
    value.to_string()
}

fn compact_endpoint(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(|ch| ch.to_lowercase())
        .collect()
}

fn scope_matches_key(scope: Option<&str>, key: &DriftKey) -> bool {
    let Some(scope) = scope.map(str::trim).filter(|scope| !scope.is_empty()) else {
        return true;
    };

    scope
        .split([',', ';'])
        .map(str::trim)
        .filter(|selector| !selector.is_empty())
        .any(|selector| selector_matches_key(selector, key))
}

fn selector_matches_key(selector: &str, key: &DriftKey) -> bool {
    if let Some((a, b)) = selector.split_once("->") {
        return normalized_link_key(a.trim(), b.trim()) == normalized_link_key(&key.a, &key.b);
    }

    endpoint_matches_selector(&key.a, selector) || endpoint_matches_selector(&key.b, selector)
}

fn endpoint_matches_selector(endpoint: &str, selector: &str) -> bool {
    let selector = selector.trim().to_lowercase();
    if selector.is_empty() {
        return true;
    }

    let endpoint = endpoint.to_lowercase();
    let endpoint_normalized = normalize_endpoint(&endpoint);
    let selector_normalized = normalize_endpoint(&selector);
    let endpoint_compact = compact_endpoint(&endpoint);
    let selector_compact = compact_endpoint(&selector);

    if selector.contains('*') {
        let compact_pattern: String = selector
            .chars()
            .filter(|ch| ch.is_alphanumeric() || *ch == '*')
            .collect();
        wildcard_match(&selector, &endpoint)
            || wildcard_match(&selector_normalized, &endpoint_normalized)
            || (!selector_compact.is_empty() && wildcard_match(&compact_pattern, &endpoint_compact))
    } else {
        endpoint.contains(&selector)
            || endpoint_normalized.contains(&selector_normalized)
            || (!selector_compact.is_empty() && endpoint_compact.contains(&selector_compact))
    }
}

fn wildcard_match(pattern: &str, value: &str) -> bool {
    if !pattern.contains('*') {
        return pattern == value;
    }
    if pattern == "*" {
        return true;
    }

    let anchored_start = !pattern.starts_with('*');
    let anchored_end = !pattern.ends_with('*');
    let parts: Vec<&str> = pattern.split('*').filter(|part| !part.is_empty()).collect();
    if parts.is_empty() {
        return true;
    }

    let mut remaining = value;
    for (idx, part) in parts.iter().enumerate() {
        if idx + 1 == parts.len() && anchored_end {
            // The final literal must consume the suffix, not its first
            // occurrence (e.g. *leaf must match leaf/leaf).
            return remaining.ends_with(part);
        }
        let Some(pos) = remaining.find(part) else {
            return false;
        };
        if idx == 0 && anchored_start && pos != 0 {
            return false;
        }
        let next = pos + part.len();
        remaining = &remaining[next..];
    }

    true
}

fn sort_lifecycle(delta: &mut DriftLifecycleDelta) {
    delta.appeared.sort();
    delta.resolved.sort();
    delta.persisting.sort();
}

/// Full node-to-node delta: structural always; drift lifecycle when both
/// endpoints carry a reconciliation plan.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TopologyDelta {
    pub structural: StructuralDelta,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drift: Option<DriftLifecycleDelta>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::{ConnectionDef, FabricDef};

    #[test]
    fn an_unfolded_expected_run_applies_the_scope_to_each_physical_link() {
        let run = LinkRun {
            term: "rack".into(),
            row: "patch".into(),
            context: vec!["racks[0]".into()],
            count: 2,
        };
        let expected = StructuralDelta {
            runs_added: vec![run.clone()],
            ..Default::default()
        };
        let key = |rack: usize| DriftKey {
            kind: "missing".into(),
            a: format!("racks[{rack}]/server/nic0"),
            b: format!("racks[{rack}]/tor/p0"),
            extra: String::new(),
        };
        let scope = Some("racks[0]/server/nic0 -> racks[0]/tor/p0");
        assert!(explains_current_drift(&key(0), &expected, scope, &run));
        assert!(!explains_current_drift(&key(1), &expected, scope, &run));
        let unrelated = LinkRun {
            row: "replacement".into(),
            ..run
        };
        assert!(!explains_current_drift(
            &key(0),
            &expected,
            scope,
            &unrelated
        ));
    }

    fn conn(src: &str, dst: &str, len: u32) -> ConnectionDef {
        ConnectionDef {
            src_path: src.into(),
            dst_path: dst.into(),
            positions: 2,
            length_nm: Some(fabric_model::Length::from_cm(u64::from(len)).unwrap()),
            length_unknown: None,
            cable_name: None,
            bundle_name: None,
            medium: fabric_model::CableMedium::Fiber,
            mate_key: None,
            polarity: None,
            segment_cable_ids: Vec::new(),
        }
    }

    fn fabric(conns: Vec<ConnectionDef>) -> FabricDef {
        let mut f = FabricDef::default();
        f.name = "t".into();
        f.connections = conns;
        f
    }

    #[test]
    fn structural_delta_detects_add_remove_change() {
        let from = fabric(vec![conn("a.p1", "b.p1", 100), conn("a.p2", "b.p2", 100)]);
        let to = fabric(vec![conn("a.p1", "b.p1", 250), conn("a.p3", "b.p3", 100)]);
        let d = structural_delta(&from, &to);
        assert_eq!(
            d.links_changed,
            vec![("a.p1".to_string(), "b.p1".to_string())]
        );
        assert_eq!(
            d.links_added,
            vec![("a.p3".to_string(), "b.p3".to_string())]
        );
        assert_eq!(
            d.links_removed,
            vec![("a.p2".to_string(), "b.p2".to_string())]
        );
    }

    use crate::{Diff, DiffSummary, Lens, ReconcilePlan};

    fn plan(diffs: Vec<Diff>) -> ReconcilePlan {
        ReconcilePlan {
            generated_at: chrono::Utc::now(),
            lens: Lens::Mixed,
            diffs,
            summary: DiffSummary::default(),
        }
    }

    fn missing(s: &str, d: &str) -> Diff {
        Diff::Missing {
            related: Vec::new(),
            description: format!("{s}->{d}"),
            desired_src: s.into(),
            desired_dst: d.into(),
            run: None,
        }
    }

    fn key(kind: &str, s: &str, d: &str) -> DriftKey {
        let (a, b) = if s <= d {
            (s.to_string(), d.to_string())
        } else {
            (d.to_string(), s.to_string())
        };
        DriftKey {
            kind: kind.to_string(),
            a,
            b,
            extra: String::new(),
        }
    }

    fn sorted(mut keys: Vec<DriftKey>) -> Vec<DriftKey> {
        keys.sort();
        keys
    }

    #[test]
    fn drift_lifecycle_buckets_are_correct() {
        let from = plan(vec![missing("a.p1", "b.p1"), missing("a.p2", "b.p2")]);
        let to = plan(vec![missing("a.p2", "b.p2"), missing("a.p3", "b.p3")]);
        let d = drift_lifecycle_delta(&from, &to);
        assert_eq!(d.appeared, vec![drift_key(&missing("a.p3", "b.p3"))]);
        assert_eq!(d.resolved, vec![drift_key(&missing("a.p1", "b.p1"))]);
        assert_eq!(d.persisting, vec![drift_key(&missing("a.p2", "b.p2"))]);
    }

    #[test]
    fn drift_key_is_endpoint_order_independent() {
        assert_eq!(
            drift_key(&missing("a.p1", "b.p1")),
            drift_key(&missing("b.p1", "a.p1"))
        );
    }

    #[test]
    fn structural_delta_is_order_independent() {
        let f1 = fabric(vec![conn("a.p1", "b.p1", 100), conn("c.p1", "d.p1", 100)]);
        let f2 = fabric(vec![conn("c.p1", "d.p1", 100), conn("a.p1", "b.p1", 100)]);
        assert!(structural_delta(&f1, &f2).is_empty());
        let f3 = fabric(vec![conn("b.p1", "a.p1", 100), conn("d.p1", "c.p1", 100)]);
        assert!(structural_delta(&f1, &f3).is_empty());
    }

    #[test]
    fn drift_scope_wildcards_follow_exhaustive_small_string_oracle() {
        fn reference(pattern: &[u8], value: &[u8]) -> bool {
            match pattern.split_first() {
                None => value.is_empty(),
                Some((&b'*', rest)) => {
                    reference(rest, value) || (!value.is_empty() && reference(pattern, &value[1..]))
                }
                Some((&literal, rest)) => {
                    value.first() == Some(&literal) && reference(rest, &value[1..])
                }
            }
        }
        fn strings(alphabet: &[char], max_len: usize) -> Vec<String> {
            let mut all = vec![String::new()];
            let mut level = vec![String::new()];
            for _ in 0..max_len {
                level = level
                    .iter()
                    .flat_map(|prefix| alphabet.iter().map(move |ch| format!("{prefix}{ch}")))
                    .collect();
                all.extend(level.iter().cloned());
            }
            all
        }
        let values = strings(&['a', 'b'], 5);
        for pattern in strings(&['a', 'b', '*'], 5) {
            for value in &values {
                assert_eq!(
                    wildcard_match(&pattern, value),
                    reference(pattern.as_bytes(), value.as_bytes()),
                    "pattern {pattern:?}, value {value:?}"
                );
            }
        }
        assert!(wildcard_match("é*é", "ééé"));
    }

    #[test]
    fn drift_scope_repeated_suffix_and_separator_wildcards_confirm_expected_drift() {
        for (endpoint, scope) in [
            ("leaf/leaf", "*leaf"),
            ("x-l-eaf", "x_l*f"),
            ("é-l-eaf", "É_l*f"),
        ] {
            let item = key("missing", endpoint, "compute/nic");
            let drift = DriftLifecycleDelta {
                appeared: vec![item.clone()],
                ..Default::default()
            };
            let expected = StructuralDelta {
                links_added: vec![link_key(endpoint, "compute/nic")],
                ..Default::default()
            };
            let result = classify_drift_lifecycle_against_expected(&drift, &expected, Some(scope));
            assert_eq!(result.confirmed.appeared, vec![item], "scope {scope}");
            assert!(result.unexpected.appeared.is_empty());
        }
    }

    #[test]
    fn drift_scope_punctuation_does_not_silently_become_global() {
        let item = key("missing", "rack/leaf", "compute/nic");
        let drift = DriftLifecycleDelta {
            appeared: vec![item.clone()],
            ..Default::default()
        };
        let expected = StructuralDelta {
            links_added: vec![link_key("rack/leaf", "compute/nic")],
            ..Default::default()
        };
        for scope in ["_", "*_", "é", "rá*"] {
            let result = classify_drift_lifecycle_against_expected(&drift, &expected, Some(scope));
            assert!(result.confirmed.appeared.is_empty(), "scope {scope}");
            assert_eq!(result.unexpected.appeared, vec![item.clone()]);
        }
        for scope in ["*", "/", "*/*", "RACK"] {
            let result = classify_drift_lifecycle_against_expected(&drift, &expected, Some(scope));
            assert_eq!(
                result.confirmed.appeared,
                vec![item.clone()],
                "scope {scope}"
            );
        }
    }

    #[test]
    fn drift_classification_confirms_expected_appeared_drift() {
        let expected = StructuralDelta {
            links_added: vec![link_key("rack_7/leaf0/p1", "rack_7/compute0/nic0")],
            links_removed: vec![link_key("rack_7/leaf0/p2", "rack_7/compute1/nic0")],
            links_changed: vec![link_key("rack_7/leaf0/p3", "rack_7/compute2/nic0")],
            ..Default::default()
        };
        let expected_missing = key("missing", "rack_7/leaf0/p1", "rack_7/compute0/nic0");
        let expected_unexpected = key("unexpected", "rack_7/leaf0/p2", "rack_7/compute1/nic0");
        let expected_conflict = key("conflict", "rack_7/leaf0/p3", "rack_7/compute2/nic0");
        let unrelated = key("missing", "rack_9/leaf0/p1", "rack_9/compute0/nic0");
        let drift = DriftLifecycleDelta {
            appeared: vec![
                expected_missing.clone(),
                expected_unexpected.clone(),
                expected_conflict.clone(),
                unrelated.clone(),
            ],
            resolved: Vec::new(),
            persisting: Vec::new(),
        };

        let classified = classify_drift_lifecycle_against_expected(&drift, &expected, None);

        assert_eq!(
            classified.confirmed.appeared,
            sorted(vec![
                expected_conflict,
                expected_missing,
                expected_unexpected
            ])
        );
        assert_eq!(classified.unexpected.appeared, vec![unrelated]);
    }

    #[test]
    fn drift_classification_keeps_out_of_scope_keys_unexpected() {
        let expected = StructuralDelta {
            links_added: vec![
                link_key("dc/rack_7/leaf0/p1", "dc/rack_7/compute0/nic0"),
                link_key("dc/rack_8/leaf0/p1", "dc/rack_8/compute0/nic0"),
            ],
            links_removed: Vec::new(),
            links_changed: Vec::new(),
            ..Default::default()
        };
        let rack7 = key("missing", "dc/rack_7/leaf0/p1", "dc/rack_7/compute0/nic0");
        let rack8 = key("missing", "dc/rack_8/leaf0/p1", "dc/rack_8/compute0/nic0");
        let drift = DriftLifecycleDelta {
            appeared: vec![rack7.clone(), rack8.clone()],
            resolved: Vec::new(),
            persisting: Vec::new(),
        };

        // Scope selectors here intentionally cover only conservative local
        // matching: rack/tier/device/link substrings plus explicit a->b links,
        // not the full timeline selector grammar.
        let substring_scope =
            classify_drift_lifecycle_against_expected(&drift, &expected, Some("rack7"));
        assert_eq!(substring_scope.confirmed.appeared, vec![rack7.clone()]);
        assert_eq!(substring_scope.unexpected.appeared, vec![rack8.clone()]);

        let explicit_link_scope = classify_drift_lifecycle_against_expected(
            &drift,
            &expected,
            Some("dc/rack_8/leaf0/p1 -> dc/rack_8/compute0/nic0"),
        );
        assert_eq!(explicit_link_scope.confirmed.appeared, vec![rack8.clone()]);
        assert_eq!(explicit_link_scope.unexpected.appeared, vec![rack7.clone()]);
    }

    #[test]
    fn drift_classification_confirms_resolved_planned_change_keys() {
        let expected = StructuralDelta {
            links_added: vec![link_key("rack7/leaf0/p1", "rack7/compute0/nic0")],
            links_removed: vec![link_key("rack7/leaf0/p2", "rack7/compute1/nic0")],
            links_changed: vec![link_key("rack7/leaf0/p3", "rack7/compute2/nic0")],
            ..Default::default()
        };
        let installed = key("missing", "rack7/leaf0/p1", "rack7/compute0/nic0");
        let removed = key("unexpected", "rack7/leaf0/p2", "rack7/compute1/nic0");
        let length_fixed = key("conflict", "rack7/leaf0/p3", "rack7/compute2/nic0");
        let unrelated = key("unexpected", "rack9/leaf0/p2", "rack9/compute1/nic0");
        let drift = DriftLifecycleDelta {
            appeared: Vec::new(),
            resolved: vec![
                installed.clone(),
                removed.clone(),
                length_fixed.clone(),
                unrelated.clone(),
            ],
            persisting: Vec::new(),
        };

        let classified = classify_drift_lifecycle_against_expected(&drift, &expected, None);

        assert_eq!(
            classified.confirmed.resolved,
            sorted(vec![installed, length_fixed, removed])
        );
        assert_eq!(classified.unexpected.resolved, vec![unrelated]);
    }

    #[test]
    fn drift_classification_confirms_expected_conflict_and_unexpected_runs() {
        let mk_run = |row: &str, count: u64| LinkRun {
            term: "rack".into(),
            row: row.into(),
            context: vec!["racks[0]".into()],
            count,
        };
        let added_run = mk_run("add_cable", 2);
        let removed_run = mk_run("rem_cable", 3);
        let changed_run = mk_run("chg_cable", 4);
        let unrelated_run = mk_run("other_cable", 5);

        let expected = StructuralDelta {
            runs_added: vec![added_run.clone()],
            runs_removed: vec![removed_run.clone()],
            runs_changed: vec![changed_run.clone()],
            ..Default::default()
        };
        assert_eq!(expected.added_count(), 2);
        assert_eq!(expected.removed_count(), 3);
        assert_eq!(expected.changed_count(), 4);
        let diffs = vec![
            Diff::Missing {
                description: "missing".into(),
                desired_src: "racks[0]/s0/nic0".into(),
                desired_dst: "racks[0]/tor/p0".into(),
                related: Vec::new(),
                run: Some(added_run),
            },
            Diff::Unexpected {
                description: "unexpected".into(),
                observed_src: "racks[0]/s0/nic1".into(),
                observed_dst: "racks[0]/tor/p1".into(),
                cable_id: None,
                evidence: crate::Evidence::import_now("test"),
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
                evidence: crate::Evidence::import_now("test"),
                run: Some(changed_run),
            },
            Diff::Conflict {
                description: "unplanned conflict".into(),
                desired_src: "racks[0]/s0/nic3".into(),
                desired_dst: "racks[0]/tor/p3".into(),
                field: "length_m".into(),
                desired_value: "2.00".into(),
                observed_value: "1.00".into(),
                evidence: crate::Evidence::import_now("test"),
                run: Some(unrelated_run),
            },
        ];
        let to = plan(diffs.clone());
        let from = plan(Vec::new());
        let drift = drift_lifecycle_delta(&from, &to);
        let classified = classify_drift_lifecycle_against_expected(&drift, &expected, None);

        assert_eq!(
            classified.confirmed.appeared,
            sorted(vec![
                drift_key(&diffs[0]),
                drift_key(&diffs[1]),
                drift_key(&diffs[2]),
            ])
        );
        assert_eq!(classified.unexpected.appeared, vec![drift_key(&diffs[3])]);
    }
}
