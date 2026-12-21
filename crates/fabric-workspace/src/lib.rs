//! # fabric-workspace
//!
//! File-backed workspace for datacenter fabric lifecycle management.
//!
//! A workspace persists the desired state (design), observed state (gathered from
//! CSV/DCIM), reconciliation plans (diffs), and an append-only audit trail.
//!
//! ## Directory Layout
//!
//! ```text
//! my-fabric.workspace/
//!   workspace.json         # metadata (document kind computwin.workspace-meta, version 1)
//!   desired/
//!     model.sqlite         # the sealed term model, byte for byte as the build wrote it
//!     trust/model.sqlite.json # its seal; the reader the binary registers verifies the pair
//!   observed/
//!     snapshot_<ts>_<digest>.json # strict versioned observed snapshots
//!     LATEST.json          # kind- and digest-bound ref to the current snapshot
//!   plans/
//!     plan_<ts>_<digest>.json # receipt-bound reconciliation plans
//!     LATEST.json          # kind- and digest-bound ref to the current plan
//!   audit/
//!     log.jsonl            # append-only canonical audit rows
//!   timeline/              # content-addressed desired-v1 snapshots and structural-delta-v1
//!                          # blobs, the change-v1/observed index.jsonl and refs
//! ```
//!
//! A revision is committed to the timeline (HEAD-desired, whose blob holds
//! the model and its seal) before the desired model and then its seal are
//! replaced; a model left without a valid seal by an interrupted save is read
//! from HEAD-desired only when it is byte-identical to HEAD's model, and a
//! workspace with desired history but neither file reads HEAD-desired.

pub mod desired;
pub mod documents;
pub mod price_list;
mod slot;
pub mod timeline;
pub use desired::{
    register_term_model_reader, register_term_resolver, DesiredState, RangesFn, RouteInfo,
    RoutePointsFn, SharedTermModel, TermFacts, TermModel, TermModelReader, TermRead,
    TermResolverFactory,
};

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use fabric_reconcile::codec::Sha256Digest;
use fabric_reconcile::receipt::{
    CurrentPlanInputs, DesiredStateDigest, ReconcilePlanDocument, ReconcilePolicy,
    ValidatedReconcilePlan,
};
use fabric_reconcile::ObservedTopology;
use slot::{OBSERVED_SLOT, PLAN_SLOT};

/// Workspace metadata file.
const META_FILE: &str = "workspace.json";

/// The files of a sealed term model as the desired state: the model, then its seal.
const DESIRED_TERM: [&str; 2] = ["desired/model.sqlite", "desired/trust/model.sqlite.json"];

// ─── Workspace metadata ───────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceMeta {
    pub name: String,
    pub created: DateTime<Utc>,
    pub last_modified: DateTime<Utc>,
}

// ─── Audit trail ──────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditEntry {
    pub timestamp: DateTime<Utc>,
    pub action: AuditAction,
    pub user: String,
    pub details: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum AuditAction {
    DesignSaved,
    ObservedGathered {
        provider: String,
    },
    PlanGenerated {
        missing: usize,
        unexpected: usize,
        conflicts: usize,
    },
    /// Construction artifacts were rendered to files. No physical, desired or
    /// observed state changed. `formats` names the families the set wrote,
    /// plus `artifact_set_manifest`; `manifest_digest` binds the artifact-set
    /// manifest; `plan_digest` is the approved plan the set bound, also when
    /// that plan produced no work orders; `details` says why requested work
    /// orders were not written (RT-ARCH-767).
    ArtifactsGenerated {
        formats: Vec<String>,
        manifest_digest: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plan_digest: Option<String>,
    },
}

impl AuditEntry {
    pub fn now(action: AuditAction, details: impl Into<String>) -> Self {
        Self {
            timestamp: Utc::now(),
            action,
            user: whoami(),
            details: details.into(),
        }
    }
}

fn whoami() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "unknown".into())
}

// ─── Workspace ────────────────────────────────────────────────────

#[derive(Debug)]
pub struct Workspace {
    pub root: PathBuf,
    pub meta: WorkspaceMeta,
}

impl Workspace {
    /// Create a new workspace at the given path.
    pub fn create(path: &Path, name: &str) -> Result<Self> {
        if path.exists() {
            anyhow::bail!("Workspace already exists at {}", path.display());
        }

        // Create directory structure
        fs::create_dir_all(path.join("desired"))?;
        fs::create_dir_all(path.join("observed"))?;
        fs::create_dir_all(path.join("plans"))?;
        fs::create_dir_all(path.join("audit"))?;

        let now = Utc::now();
        let meta = WorkspaceMeta {
            name: name.to_string(),
            created: now,
            last_modified: now,
        };

        let ws = Self {
            root: path.to_path_buf(),
            meta,
        };
        ws.save_meta()?;

        Ok(ws)
    }

    /// Open an existing workspace.
    pub fn open(path: &Path) -> Result<Self> {
        let meta_path = path.join(META_FILE);
        let bytes = fs::read(&meta_path)
            .with_context(|| format!("Failed to read {}", meta_path.display()))?;
        let meta = documents::decode_meta(&bytes).context("Failed to parse workspace.json")?;

        Ok(Self {
            root: path.to_path_buf(),
            meta,
        })
    }

    /// Open an existing workspace, or create a new one if it doesn't exist.
    pub fn open_or_create(path: &Path, name: &str) -> Result<Self> {
        if path.join(META_FILE).exists() {
            Self::open(path)
        } else {
            Self::create(path, name)
        }
    }

    // ── Desired state ─────────────────────────────────────────────

    /// Load the verified desired state (the sealed SQLite term model).
    /// A workspace with desired history but neither file reads HEAD-desired
    /// ([`Self::current_desired_state`]); one with neither is an error.
    ///
    /// A save that stopped after the model was replaced but before its seal
    /// leaves a model whose seal is missing or stale. Such a model is
    /// accepted only when its bytes equal the model of the timeline's
    /// HEAD-desired revision, which was committed before the pair was
    /// written; HEAD's state is returned. Any other model whose pair does
    /// not verify is rejected with the pair's error. Reads never write.
    ///
    /// Only a workspace with no desired state says to run `design`; a state
    /// that exists but cannot be admitted (for example one written in a
    /// superseded format) reports its own reason.
    pub fn load_desired(&self) -> Result<DesiredState> {
        self.current_desired_state()?
            .context("No desired state found. Run 'design' first.")
    }
    /// The current desired state, or `None` for a workspace with neither a
    /// desired pair nor desired history.
    ///
    /// With neither pair file present, the state is HEAD-desired's: a first
    /// save stopped after its timeline commit and before the model was
    /// written. Otherwise the pair is loaded as [`Self::load_desired`]
    /// describes; a seal without its model is an error.
    pub fn current_desired_state(&self) -> Result<Option<DesiredState>> {
        if !self.has_desired() {
            return self.head_desired_state();
        }
        self.load_desired_pair().map(Some)
    }
    fn load_desired_pair(&self) -> Result<DesiredState> {
        let model_path = self.root.join(DESIRED_TERM[0]);
        let seal = fs::read(self.root.join(DESIRED_TERM[1]))
            .context("read desired native integrity sidecar");
        let pair = seal.and_then(|seal| {
            Ok(DesiredState::TermModel(TermModel::read(
                &model_path,
                &seal,
                "workspace commands",
            )?))
        });
        let error = match pair {
            Ok(state) => return Ok(state),
            Err(error) => error,
        };
        match self.head_desired_state() {
            Ok(Some(head)) => {
                let DesiredState::TermModel(model) = &head;
                let same = fs::read(&model_path)
                    .map(|bytes| model.model_bytes() == bytes)
                    .unwrap_or(false);
                if same {
                    Ok(head)
                } else {
                    Err(error
                        .context("desired model is neither sealed nor identical to HEAD-desired"))
                }
            }
            Ok(None) => Err(error),
            Err(head) => Err(error.context(format!("HEAD-desired cannot be read: {head:#}"))),
        }
    }
    /// The complete state of the timeline's HEAD-desired revision, if any.
    fn head_desired_state(&self) -> Result<Option<DesiredState>> {
        Ok(
            timeline::change::head_desired_snapshot(&timeline::TimelineStore::read_only(
                &self.root,
            ))?
            .map(timeline::canonical::DesiredSnapshot::into_state),
        )
    }
    /// Whether any desired-state artifact exists, including incomplete native pairs.
    pub fn has_desired(&self) -> bool {
        DESIRED_TERM.iter().any(|p| self.root.join(p).exists())
    }
    /// Persist a prevalidated complete state; each file replacement is atomic
    /// and durable.
    ///
    /// **Caller precondition:** in a workspace with desired history, `state`
    /// must already be the timeline's HEAD-desired revision, committed by
    /// the caller after it checked the prior pair against HEAD (as
    /// `computwin design`, `change apply` and `change revert` do). This
    /// method checks neither: it writes whatever it is given. A state that
    /// is not HEAD-desired leaves a pair that diverges from history:
    /// `design`, `change apply` and `change revert` then refuse it until
    /// `capture` records it (tests use exactly that to simulate a direct
    /// edit).
    ///
    /// The document is replaced before its seal. Because HEAD-desired was
    /// committed first, a save interrupted between the two replacements (or
    /// before either) is recovered by [`Self::load_desired`] from
    /// HEAD-desired. This does not recheck the prior pair: after the commit
    /// it would compare the old document with the new HEAD and refuse the
    /// save that repairs it.
    pub fn save_desired_state(&mut self, state: &DesiredState) -> Result<()> {
        self.save_prepared_desired_state(&timeline::canonical::PreparedDesiredSnapshot::new(state)?)
    }
    /// [`Self::save_desired_state`] for a state the caller already prepared: the document and its
    /// seal come from that preparation, which decoded the bytes unless its state carried the proof
    /// that a decode already validated exactly them. Nothing is encoded or decoded again here.
    /// The same precondition applies.
    pub fn save_prepared_desired_state(
        &mut self,
        prepared: &timeline::canonical::PreparedDesiredSnapshot<'_>,
    ) -> Result<()> {
        let state = prepared.state();
        desired::atomic_write(&self.root.join(DESIRED_TERM[0]), prepared.document())?;
        desired::atomic_write(&self.root.join(DESIRED_TERM[1]), &prepared.seal()?)?;
        self.touch()?;
        self.append_audit(AuditEntry::now(
            AuditAction::DesignSaved,
            format!("Saved complete desired state '{}'", state.name()),
        ))?;
        Ok(())
    }

    /// Remove the active desired model files when reverting a genesis change back to the empty
    /// desired state.
    pub fn clear_desired(&mut self) -> Result<()> {
        for relative in DESIRED_TERM {
            let path = self.root.join(relative);
            if path.exists() {
                fs::remove_file(&path)
                    .with_context(|| format!("remove desired file {}", path.display()))?;
            }
        }
        let authority = self.root.join("desired/authority.json");
        if authority.exists() {
            fs::remove_file(&authority).with_context(|| {
                format!("remove desired authority file {}", authority.display())
            })?;
        }
        self.touch()?;
        self.append_audit(AuditEntry::now(
            AuditAction::DesignSaved,
            "Cleared desired state to empty baseline",
        ))?;
        Ok(())
    }

    // ── Observed state ────────────────────────────────────────────

    /// Save an observed snapshot through its strict versioned codec and move
    /// the `observed/LATEST.json` ref to it. Returns the snapshot path.
    pub fn save_observed(&mut self, observed: &ObservedTopology) -> Result<PathBuf> {
        let bytes = fabric_reconcile::codec::encode_observed_snapshot(observed)
            .context("Failed to encode observed snapshot")?;
        fabric_reconcile::codec::decode_observed_snapshot(&bytes)
            .context("Observed snapshot does not round-trip through its codec")?;
        let path = OBSERVED_SLOT.commit(&self.root, &bytes)?;
        self.touch()?;
        Ok(path)
    }

    /// Load the observed snapshot named by `observed/LATEST.json`, verifying
    /// its kind, digest and strict encoding. Filename order is never consulted.
    pub fn load_latest_observed(&self) -> Result<Option<ObservedTopology>> {
        let Some(bytes) = OBSERVED_SLOT.load(&self.root)? else {
            return Ok(None);
        };
        Ok(Some(
            fabric_reconcile::codec::decode_observed_snapshot(&bytes)
                .context("Failed to decode the latest observed snapshot")?,
        ))
    }

    // ── Plans ─────────────────────────────────────────────────────

    /// Digest of the complete canonical desired state.
    pub fn desired_state_digest(&self) -> Result<(DesiredState, DesiredStateDigest)> {
        let state = self.load_desired()?;
        let hex = timeline::canonical::state_id(&state)?;
        let digest = Sha256Digest::from_hex(&hex).map_err(anyhow::Error::msg)?;
        Ok((state, DesiredStateDigest(digest)))
    }

    /// Reconcile the current validated desired state against the latest
    /// validated observed snapshot under an explicit policy.
    pub fn mint_plan(
        &self,
        policy: ReconcilePolicy,
        as_of: DateTime<Utc>,
    ) -> Result<ReconcilePlanDocument> {
        let (state, desired_digest) = self.desired_state_digest()?;
        let observed = self
            .load_latest_observed()?
            .ok_or_else(|| anyhow::anyhow!("No observed state found. Run 'gather' first."))?;
        let held = DesiredHeld::of(&state)?;
        let inputs = CurrentPlanInputs {
            desired: held.input(),
            desired_digest,
            observed: &observed,
        };
        Ok(ReconcilePlanDocument::mint(&inputs, policy, as_of)?)
    }

    /// [`Self::mint_plan`] evaluated at the current instant.
    pub fn mint_plan_now(&self, policy: ReconcilePolicy) -> Result<ReconcilePlanDocument> {
        self.mint_plan(policy, Utc::now())
    }

    /// Persist a plan document and move `plans/LATEST.json` to it. The plan
    /// must still describe the current desired and observed inputs.
    pub fn save_plan(&mut self, plan: &ReconcilePlanDocument) -> Result<PathBuf> {
        self.with_current_plan_inputs(|inputs| Ok(plan.check_fresh(inputs)?))
            .context("Refusing to save a reconciliation plan for stale inputs")?;
        let bytes = plan
            .encode()
            .context("Failed to encode reconciliation plan")?;
        ReconcilePlanDocument::decode(&bytes)
            .context("Reconciliation plan does not round-trip through its codec")?;
        let path = PLAN_SLOT.commit(&self.root, &bytes)?;
        self.touch()?;
        Ok(path)
    }

    /// Strictly decode the plan named by `plans/LATEST.json` for read-only
    /// display. The result is not an operational witness.
    pub fn load_latest_plan(&self) -> Result<Option<ReconcilePlanDocument>> {
        let Some(bytes) = PLAN_SLOT.load(&self.root)? else {
            return Ok(None);
        };
        Ok(Some(ReconcilePlanDocument::decode(&bytes).context(
            "Failed to decode the latest reconciliation plan",
        )?))
    }

    /// Load the latest plan only if it is approved and a recomputation from
    /// the current desired state and observed snapshot reproduces it.
    pub fn load_operational_plan(&self) -> Result<Option<ValidatedReconcilePlan>> {
        let Some(plan) = self.load_latest_plan()? else {
            return Ok(None);
        };
        let validated = self
            .with_current_plan_inputs(|inputs| Ok(plan.validate_operational(inputs)?))
            .context("Latest reconciliation plan is not operational")?;
        Ok(Some(validated))
    }

    fn with_current_plan_inputs<T>(
        &self,
        f: impl FnOnce(&CurrentPlanInputs<'_>) -> Result<T>,
    ) -> Result<T> {
        let (state, desired_digest) = self.desired_state_digest()?;
        let observed = self.load_latest_observed()?.ok_or_else(|| {
            anyhow::anyhow!("reconciliation plan is stale: no observed snapshot is current")
        })?;
        let held = DesiredHeld::of(&state)?;
        f(&CurrentPlanInputs {
            desired: held.input(),
            desired_digest,
            observed: &observed,
        })
    }

    // ── Audit trail ───────────────────────────────────────────────

    /// Append a canonical audit row. The new row must round-trip, and the
    /// existing log must end with a complete, valid row, so a torn or
    /// malformed tail is never extended. Only that last row is decoded, so an
    /// append costs the same however long the log is (RT-ARCH-762); full-log
    /// validation is [`Self::read_audit`].
    pub fn append_audit(&self, entry: AuditEntry) -> Result<()> {
        let path = self.root.join("audit/log.jsonl");
        let row = documents::encode_audit_entry(&entry).context("Failed to encode audit entry")?;
        documents::decode_audit_entry(&row).context("Audit entry does not round-trip")?;
        let existing = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                return Err(
                    anyhow::Error::new(error).context(format!("Failed to read {}", path.display()))
                )
            }
        };
        documents::decode_audit_log_tail(&existing)
            .context("Refusing to append to an invalid audit log")?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        file.write_all(&row)?;
        file.sync_all()?;
        Ok(())
    }

    /// Read all audit entries through the strict row codec.
    pub fn read_audit(&self) -> Result<Vec<AuditEntry>> {
        let path = self.root.join("audit/log.jsonl");
        if !path.exists() {
            return Ok(Vec::new());
        }
        let bytes = fs::read(&path)?;
        Ok(documents::decode_audit_log(&bytes)?)
    }

    // ── Internal helpers ──────────────────────────────────────────

    fn save_meta(&self) -> Result<()> {
        let bytes =
            documents::encode_meta(&self.meta).context("Failed to encode workspace.json")?;
        desired::atomic_write(&self.root.join(META_FILE), &bytes)
    }

    fn touch(&mut self) -> Result<()> {
        self.meta.last_modified = Utc::now();
        self.save_meta()
    }
}

#[cfg(test)]
mod term_model_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_workspace_create_and_open() {
        let dir = tempfile::tempdir().unwrap();
        let ws_path = dir.path().join("test.workspace");

        // Create
        let ws = Workspace::create(&ws_path, "test-fabric").unwrap();
        assert_eq!(ws.meta.name, "test-fabric");
        assert!(ws_path.join("desired").is_dir());
        assert!(ws_path.join("observed").is_dir());
        assert!(ws_path.join("plans").is_dir());
        assert!(ws_path.join("audit").is_dir());
        assert!(ws_path.join("workspace.json").is_file());
        assert!(!ws_path.join("workspace.yaml").exists());

        // Open
        let ws2 = Workspace::open(&ws_path).unwrap();
        assert_eq!(ws2.meta.name, "test-fabric");
    }

    #[test]
    fn test_workspace_save_and_load_desired() {
        let dir = tempfile::tempdir().unwrap();
        let ws_path = dir.path().join("test.workspace");

        let mut ws = Workspace::create(&ws_path, "test-fabric").unwrap();
        let state = term_model_tests::term("test_fabric", 2);

        ws.save_desired_state(&state).unwrap();
        assert!(ws.has_desired());

        let loaded = ws.load_desired().unwrap();
        assert_eq!(loaded.name(), "test_fabric");
        assert_eq!(term_model_tests::leaf_placements(&loaded), 2);
    }

    /// HEAD-desired is the commit point of a desired save (RT-ARCH-768), so
    /// each timeline write must reach disk before the next one names it, and
    /// the HEAD-desired ref before the model is replaced: a crash must never
    /// leave a renamed model whose HEAD-desired commit was lost.
    #[test]
    fn a_desired_save_orders_its_timeline_commit_to_disk_before_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ws");
        let mut ws = Workspace::create(&root, "test-fabric").unwrap();
        let store = timeline::TimelineStore::open(&root).unwrap();
        let state = term_model_tests::term("test_fabric", 1);
        let events = desired::durability_observation::events(|| {
            timeline::change::apply_state_change(&store, &state, "first", None, None).unwrap();
            ws.save_desired_state(&state).unwrap();
        });
        let at = |event: &str, path: &Path| {
            events
                .iter()
                .position(|(e, p)| *e == event && p == path)
                .unwrap_or_else(|| panic!("no {event} {} in {events:#?}", path.display()))
        };
        let last = |event: &str, path: &Path| {
            events
                .iter()
                .rposition(|(e, p)| *e == event && p == path)
                .unwrap_or_else(|| panic!("no {event} {} in {events:#?}", path.display()))
        };
        let timeline = root.join("timeline");
        let objects = timeline.join("objects/sha256");
        let index = timeline.join("index.jsonl");
        let refs = timeline.join("refs.json");
        let model = root.join("desired/model.sqlite");
        let seal = root.join("desired/trust/model.sqlite.json");
        // Every blob rename is made durable before the index row names it.
        for (position, (event, path)) in events.iter().enumerate() {
            if *event == "renamed" && path.parent() == Some(objects.as_path()) {
                let synced = events[position..]
                    .iter()
                    .position(|(e, p)| *e == "dir-synced" && p == &objects)
                    .map(|offset| position + offset)
                    .unwrap_or_else(|| panic!("blob {} never dir-synced", path.display()));
                assert!(synced < at("file-synced", &index), "{events:#?}");
            }
        }
        // The index row is durable before HEAD-desired points to it, and the
        // HEAD-desired rename is durable before the model is replaced.
        assert!(
            at("file-synced", &index) < at("renamed", &refs),
            "{events:#?}"
        );
        let head_committed = last("dir-synced", &timeline);
        assert!(at("renamed", &refs) < head_committed, "{events:#?}");
        assert!(head_committed < at("renamed", &model), "{events:#?}");
        // The pair's own renames are durable too.
        assert!(at("renamed", &model) < at("dir-synced", &root.join("desired")));
        assert!(at("renamed", &seal) < at("dir-synced", &root.join("desired/trust")));
    }

    #[test]
    fn audit_append_decodes_only_the_new_row_and_the_log_tail() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::create(&dir.path().join("ws"), "test-fabric").unwrap();
        for index in 0..40 {
            ws.append_audit(AuditEntry::now(
                AuditAction::DesignSaved,
                format!("row {index}"),
            ))
            .unwrap();
        }
        let decodes = documents::audit_row_decodes(|| {
            ws.append_audit(AuditEntry::now(AuditAction::DesignSaved, "next"))
                .unwrap()
        });
        assert_eq!(
            decodes, 2,
            "the new row's round trip plus the existing last row"
        );
        // read_audit stays fully strict.
        let path = ws.root.join("audit/log.jsonl");
        let log = fs::read_to_string(&path).unwrap();
        let mut rows: Vec<&str> = log.split_inclusive('\n').collect();
        rows[0] = "{malformed}\n";
        fs::write(&path, rows.concat()).unwrap();
        let error = ws.read_audit().unwrap_err();
        assert!(format!("{error:#}").contains("row 1"), "{error:#}");
    }

    #[test]
    fn test_workspace_audit_trail() {
        let dir = tempfile::tempdir().unwrap();
        let ws_path = dir.path().join("test.workspace");

        let ws = Workspace::create(&ws_path, "test-fabric").unwrap();

        ws.append_audit(AuditEntry::now(AuditAction::DesignSaved, "initial design"))
            .unwrap();
        ws.append_audit(AuditEntry::now(
            AuditAction::ArtifactsGenerated {
                formats: vec!["cable_schedule".into()],
                manifest_digest: "sha256:00".into(),
                plan_digest: None,
            },
            "generated artifacts",
        ))
        .unwrap();

        let entries = ws.read_audit().unwrap();
        assert_eq!(entries.len(), 2);
        assert!(matches!(entries[0].action, AuditAction::DesignSaved));
    }

    #[test]
    fn artifacts_generated_rows_carry_the_manifest_and_plan_references() {
        let action = AuditAction::ArtifactsGenerated {
            formats: vec!["bom".into()],
            manifest_digest: "sha256:00".into(),
            plan_digest: None,
        };
        let text = serde_json::to_string(&action).unwrap();
        assert_eq!(
            text,
            r#"{"ArtifactsGenerated":{"formats":["bom"],"manifest_digest":"sha256:00"}}"#
        );
        assert_eq!(serde_json::from_str::<AuditAction>(&text).unwrap(), action);
        // A row without the manifest digest, and a row naming an unknown
        // field, are rejected.
        assert!(serde_json::from_str::<AuditAction>(
            r#"{"ArtifactsGenerated":{"formats":["bom"]}}"#
        )
        .is_err());
        assert!(serde_json::from_str::<AuditAction>(
            r#"{"ArtifactsGenerated":{"formats":[],"manifest_digest":"sha256:00","applied":true}}"#
        )
        .is_err());
        // The pre-rename `Applied` action is not an audit action.
        assert!(serde_json::from_str::<AuditAction>(r#"{"Applied":{"changes":3}}"#).is_err());
    }

    #[test]
    fn test_workspace_open_or_create() {
        let dir = tempfile::tempdir().unwrap();
        let ws_path = dir.path().join("test.workspace");

        // First call creates
        let ws1 = Workspace::open_or_create(&ws_path, "test-fabric").unwrap();
        assert_eq!(ws1.meta.name, "test-fabric");

        // Second call opens
        let ws2 = Workspace::open_or_create(&ws_path, "ignored-name").unwrap();
        assert_eq!(ws2.meta.name, "test-fabric");
    }

    #[test]
    fn workspace_meta_is_a_versioned_json_document() {
        let dir = tempfile::tempdir().unwrap();
        let ws_path = dir.path().join("test.workspace");
        Workspace::create(&ws_path, "json-meta").unwrap();
        let text = fs::read_to_string(ws_path.join("workspace.json")).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["kind"], crate::documents::WORKSPACE_META_KIND);
        assert_eq!(value["version"], 1);
        assert_eq!(value["payload"]["name"], "json-meta");
    }
}

/// What a plan reads of a desired state: a term model's resolver.
struct DesiredHeld(Box<dyn fabric_reconcile::term_plan::TermResolver>);

impl DesiredHeld {
    fn of(state: &DesiredState) -> Result<Self> {
        let DesiredState::TermModel(model) = state;
        Ok(Self(model.resolver()?))
    }

    fn input(&self) -> fabric_reconcile::receipt::DesiredInput<'_> {
        fabric_reconcile::receipt::DesiredInput::Terms(&*self.0)
    }
}
