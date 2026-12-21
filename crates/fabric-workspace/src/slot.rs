//! Latest-document slots bound by kind and digest, not filename order.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::Utc;

use fabric_reconcile::codec::{Sha256Digest, OBSERVED_SNAPSHOT_KIND};
use fabric_reconcile::receipt::PLAN_DOCUMENT_KIND;

use crate::desired::atomic_write;
use crate::documents::{decode_latest_ref, encode_latest_ref, LatestRef};

pub(crate) const LATEST_FILE: &str = "LATEST.json";
/// Prefix of staging files written by [`atomic_write`]; never referenced.
const STAGING_PREFIX: &str = ".snapshot-";
const DIGEST_SUFFIX_LEN: usize = 16;

pub(crate) struct Slot {
    pub dir: &'static str,
    pub prefix: &'static str,
    pub kind: &'static str,
}

pub(crate) const OBSERVED_SLOT: Slot = Slot {
    dir: "observed",
    prefix: "snapshot_",
    kind: OBSERVED_SNAPSHOT_KIND,
};

pub(crate) const PLAN_SLOT: Slot = Slot {
    dir: "plans",
    prefix: "plan_",
    kind: PLAN_DOCUMENT_KIND,
};

impl Slot {
    /// `<prefix><YYYYMMDDTHHMMSS>_<nanos>Z_<16 hex of digest>.json`.
    fn is_document_name(&self, name: &str) -> bool {
        let Some(stem) = name
            .strip_prefix(self.prefix)
            .and_then(|rest| rest.strip_suffix(".json"))
        else {
            return false;
        };
        let parts: Vec<&str> = stem.split('_').collect();
        let [stamp, nanos, digest] = parts.as_slice() else {
            return false;
        };
        let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        stamp.len() == 15
            && stamp.as_bytes()[8] == b'T'
            && digits(&stamp[..8])
            && digits(&stamp[9..])
            && nanos.len() == 10
            && nanos.ends_with('Z')
            && digits(&nanos[..9])
            && digest.len() == DIGEST_SUFFIX_LEN
            && digest
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }

    /// Validate the directory and report whether it contains a published document.
    fn preflight(&self, root: &Path) -> Result<bool> {
        let dir = root.join(self.dir);
        if !dir.exists() {
            return Ok(false);
        }
        let mut has_documents = false;
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name == LATEST_FILE
                || (name.starts_with(STAGING_PREFIX) && entry.file_type()?.is_file())
            {
                continue;
            }
            anyhow::ensure!(
                entry.file_type()?.is_file() && self.is_document_name(&name),
                "{}/{} is not a {} document owned by this workspace slot \
                 (bare or foreign documents are rejected)",
                self.dir,
                name,
                self.kind
            );
            has_documents = true;
        }
        Ok(has_documents)
    }

    /// Write `bytes` as a new document and move the latest ref to it.
    pub fn commit(&self, root: &Path, bytes: &[u8]) -> Result<PathBuf> {
        self.preflight(root)?;
        let digest = Sha256Digest::of(bytes);
        let hex = &digest.as_str()[Sha256Digest::PREFIX.len()..];
        let file = format!(
            "{}{}_{}.json",
            self.prefix,
            Utc::now().format("%Y%m%dT%H%M%S_%9fZ"),
            &hex[..DIGEST_SUFFIX_LEN]
        );
        debug_assert!(self.is_document_name(&file));
        let reference = encode_latest_ref(&LatestRef {
            target_kind: self.kind.into(),
            file: file.clone(),
            digest,
        })?;
        let dir = root.join(self.dir);
        let path = dir.join(&file);
        anyhow::ensure!(!path.exists(), "{} already exists", path.display());
        atomic_write(&path, bytes)?;
        // The ref moves only after the complete document is durable.
        atomic_write(&dir.join(LATEST_FILE), &reference)?;
        Ok(path)
    }

    /// Bytes of the document named by the latest ref, digest-verified.
    pub fn load(&self, root: &Path) -> Result<Option<Vec<u8>>> {
        let has_documents = self.preflight(root)?;
        let dir = root.join(self.dir);
        let latest = dir.join(LATEST_FILE);
        if !latest.exists() {
            anyhow::ensure!(
                !has_documents,
                "{}/ has documents but no {LATEST_FILE} ref; refusing to guess the latest {} \
                 from filenames",
                self.dir,
                self.kind
            );
            return Ok(None);
        }
        let reference = decode_latest_ref(&fs::read(&latest)?)
            .with_context(|| format!("Failed to decode {}/{LATEST_FILE}", self.dir))?;
        anyhow::ensure!(
            reference.target_kind == self.kind,
            "{}/{LATEST_FILE} refers to kind `{}`, not `{}`",
            self.dir,
            reference.target_kind,
            self.kind
        );
        anyhow::ensure!(
            self.is_document_name(&reference.file),
            "{}/{LATEST_FILE} names `{}`, which is not a slot document",
            self.dir,
            reference.file
        );
        let bytes = fs::read(dir.join(&reference.file))
            .with_context(|| format!("Failed to read {}/{}", self.dir, reference.file))?;
        let found = Sha256Digest::of(&bytes);
        anyhow::ensure!(
            found == reference.digest,
            "{} digest mismatch for {}/{}: ref {}, file {}",
            self.kind,
            self.dir,
            reference.file,
            reference.digest,
            found
        );
        Ok(Some(bytes))
    }
}
