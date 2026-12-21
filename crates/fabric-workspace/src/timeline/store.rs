//! Content-addressed blob store + append-only index + refs.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use sha2::{Digest, Sha256};

/// On-disk timeline rooted at `<workspace>/timeline`.
pub struct TimelineStore {
    root: PathBuf,
}

impl TimelineStore {
    /// Inspect a timeline without creating or repairing any files.
    pub fn read_only(workspace_root: &Path) -> Self {
        Self {
            root: workspace_root.join("timeline"),
        }
    }

    /// Open (creating the directory tree if absent).
    pub fn open(workspace_root: &Path) -> Result<Self> {
        let root = workspace_root.join("timeline");
        let objects = root.join("objects/sha256");
        let mut created = false;
        if !objects.is_dir() {
            fs::create_dir_all(&objects)?;
            created = true;
        }
        if !root.join("index.jsonl").exists() {
            fs::write(root.join("index.jsonl"), b"")?;
            created = true;
        }
        if !root.join("refs.json").exists() {
            fs::write(root.join("refs.json"), b"{}\n")?;
            created = true;
        }
        if created {
            // Make the new scaffolding durable before any blob or row lands in it.
            for dir in [
                objects.as_path(),
                &root.join("objects"),
                &root,
                workspace_root,
            ] {
                crate::desired::sync_dir(dir)?;
            }
        }
        Ok(Self { root })
    }

    fn blob_path(&self, id: &str) -> PathBuf {
        self.root.join("objects/sha256").join(format!("{id}.blob"))
    }

    fn hash(bytes: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(bytes);
        h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
    }

    /// Write a blob keyed by the caller-supplied canonical id. Idempotent: if
    /// the blob already exists it is left untouched (dedup).
    pub fn put_blob(&self, id: &str, canonical_bytes: &[u8]) -> Result<()> {
        anyhow::ensure!(
            Self::hash(canonical_bytes) == id,
            "timeline blob ID does not match supplied bytes"
        );
        let p = self.blob_path(id);
        if p.exists() {
            anyhow::ensure!(
                self.get_blob(id)? == canonical_bytes,
                "existing timeline blob differs"
            );
            return Ok(());
        }
        crate::desired::atomic_write(&p, canonical_bytes)?;
        Ok(())
    }

    /// Read a blob, verifying its content hash matches its id (Merkle
    /// integrity). Mismatch is a hard error.
    pub fn get_blob(&self, id: &str) -> Result<Vec<u8>> {
        anyhow::ensure!(
            id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid timeline content hash"
        );
        let p = self.blob_path(id);
        let bytes = fs::read(&p).with_context(|| format!("read blob {}", p.display()))?;
        let actual = Self::hash(&bytes);
        if actual != id {
            return Err(anyhow!(
                "timeline integrity failure: blob {} hashes to {}",
                id,
                actual
            ));
        }
        Ok(bytes)
    }

    /// Append one JSON line to the commit index.
    pub fn append_index(&self, json_line: &str) -> Result<()> {
        let p = self.root.join("index.jsonl");
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&p)
            .with_context(|| format!("open index {}", p.display()))?;
        writeln!(f, "{}", json_line.trim_end())?;
        // The row must be on disk before a ref names it (RT-ARCH-768).
        f.sync_data()
            .with_context(|| format!("sync index {}", p.display()))?;
        crate::desired::durability_observation::record("file-synced", &p);
        Ok(())
    }

    /// Read all raw index lines (oldest first).
    pub fn index_lines(&self) -> Result<Vec<String>> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        let p = self.root.join("index.jsonl");
        let body = fs::read_to_string(&p)?;
        Ok(body
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.to_string())
            .collect())
    }

    /// Load refs (a flat map name -> id).
    pub fn refs(&self) -> Result<std::collections::BTreeMap<String, String>> {
        if !self.root.exists() {
            return Ok(Default::default());
        }
        let path = self.root.join("refs.json");
        let body =
            fs::read_to_string(&path).with_context(|| format!("read refs {}", path.display()))?;
        if body.trim().is_empty() {
            return Ok(std::collections::BTreeMap::new());
        }
        serde_json::from_str(&body).with_context(|| format!("parse refs {}", path.display()))
    }

    /// Set one ref. The ref file is replaced atomically and the timeline
    /// directory is synced before this returns, so a ref (HEAD-desired, the
    /// commit point of a desired save) is durable before any later write.
    pub fn set_ref(&self, name: &str, id: &str) -> Result<()> {
        let mut m = self.refs()?;
        m.insert(name.to_string(), id.to_string());
        crate::desired::atomic_write(
            &self.root.join("refs.json"),
            (serde_json::to_string(&m)? + "\n").as_bytes(),
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blob_roundtrip_and_integrity() {
        let tmp = tempfile::tempdir().unwrap();
        let s = TimelineStore::open(tmp.path()).unwrap();
        let bytes = b"desired\nx\ty\t2\t100\tFiber\n";
        let id = TimelineStore::hash(bytes);
        s.put_blob(&id, bytes).unwrap();
        assert_eq!(s.get_blob(&id).unwrap(), bytes);

        std::fs::write(s.blob_path(&id), b"tampered").unwrap();
        assert!(s.get_blob(&id).is_err());
    }

    #[test]
    fn index_and_refs_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let s = TimelineStore::open(tmp.path()).unwrap();
        s.append_index(r#"{"id":"a"}"#).unwrap();
        s.append_index(r#"{"id":"b"}"#).unwrap();
        assert_eq!(s.index_lines().unwrap().len(), 2);
        s.set_ref("HEAD-desired", "a").unwrap();
        assert_eq!(s.refs().unwrap().get("HEAD-desired").unwrap(), "a");
    }
}
