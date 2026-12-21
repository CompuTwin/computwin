//! Complete desired-state snapshots, independent of authoring languages.
use anyhow::{Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path};

/// Complete desired state: a sealed term model (`model.sqlite` and its seal).
#[derive(Debug, Clone)]
pub enum DesiredState {
    /// A sealed term model (`model.sqlite` and its seal) held as its stored terms, never as a flat
    /// fabric (RT-ARCH-1036).
    TermModel(TermModel),
}

/// The route ranges of a cable row of a term: `(start, len, signature)` over the ordinals of the
/// term's placements, or `None` where the model gives none (RT-ARCH-1036).
pub type RangesFn = std::sync::Arc<
    dyn Fn(fabric_model::normalized::TermKey, &str) -> Result<Option<RouteInfo>> + Send + Sync,
>;

pub type RoutePointsFn = std::sync::Arc<
    dyn Fn(
            fabric_model::normalized::TermKey,
            &str,
        ) -> Result<Option<fabric_model::normalized::CheckedRoutePoints>>
        + Send
        + Sync,
>;

/// What a term model knows of the routes through one cable row without listing placements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteInfo {
    /// `(start, len, signature)` over the ordinals of the term's placements.
    pub ranges: Vec<(u128, u128, u64)>,
    /// The cable rows the routes cross: a superset of the rows that own them.
    pub rows: Vec<(fabric_model::normalized::TermKey, String)>,
    /// Every route through this row and its endpoints stay inside its term placement.
    pub closed_in_owner: bool,
}

/// A read-only projection of the normalized terms. The owner also backs route readers
/// that need the other sections of the same verified store.
#[derive(Clone)]
pub struct SharedTermModel(
    std::sync::Arc<dyn AsRef<fabric_model::normalized::Model> + Send + Sync>,
);

impl SharedTermModel {
    pub fn new<T>(owner: std::sync::Arc<T>) -> Self
    where
        T: AsRef<fabric_model::normalized::Model> + Send + Sync + 'static,
    {
        Self(owner)
    }
}

impl std::ops::Deref for SharedTermModel {
    type Target = fabric_model::normalized::Model;

    fn deref(&self) -> &Self::Target {
        self.0.as_ref().as_ref()
    }
}

/// Verified term data, report rows and route queries for a desired model.
#[derive(Clone)]
pub struct TermFacts {
    pub model: SharedTermModel,
    pub checks: Vec<Value>,
    pub ranges: RangesFn,
    pub points: RoutePointsFn,
}

impl std::fmt::Debug for TermFacts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TermFacts")
            .field("terms", &self.model.terms.len())
            .field("checks", &self.checks.len())
            .finish()
    }
}

/// What the registered term-model reader gives for a model file it verified.
pub struct TermRead {
    /// The terms of the model: rows, cells and placement counts.
    pub model: SharedTermModel,
    /// The report rows the build decided, in report order.
    pub checks: Vec<Value>,
    /// The route ranges of the model's cable rows.
    pub ranges: RangesFn,
    pub points: RoutePointsFn,
    /// The seal in its canonical bytes.
    pub seal: Vec<u8>,
    /// The file digest the seal records, hex.
    pub sha256: String,
}

/// The reader of a sealed term model: `(model file, seal bytes, the name of what reads it)`. It
/// verifies the file against the seal (file digest, every term and section digest, model id), and
/// gives the stored model.
pub type TermModelReader = fn(&Path, &[u8], &str) -> Result<TermRead>;

static TERM_MODEL_READER: std::sync::RwLock<Option<TermModelReader>> = std::sync::RwLock::new(None);

/// Register the reader of sealed term models; the binary does this at start-up, as it registers
/// the producer validators. `fabric-workspace` does not depend on the engine that writes them.
pub fn register_term_model_reader(reader: TermModelReader) {
    *TERM_MODEL_READER
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(reader);
}

/// Gives the desired connections of a term model lazily: the binary registers the engine's
/// implementation next to the reader, as `fabric-workspace` does not depend on the engine.
pub type TermResolverFactory =
    fn(&TermFacts) -> Result<Box<dyn fabric_reconcile::term_plan::TermResolver>>;

static TERM_RESOLVER: std::sync::RwLock<Option<TermResolverFactory>> = std::sync::RwLock::new(None);

/// Register the factory of term resolvers; the binary does this at start-up.
pub fn register_term_resolver(factory: TermResolverFactory) {
    *TERM_RESOLVER
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(factory);
}

fn term_model_reader() -> Result<TermModelReader> {
    TERM_MODEL_READER
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .context("no reader of sealed term models is registered")
}

/// A sealed term model held as a desired state: the exact bytes of the file, its canonical seal,
/// and the stored model the registered reader read once from the verified file. The fields are
/// private: a value exists only for a file the reader verified in this process, and its bytes are
/// those that were verified.
#[derive(Debug, Clone)]
pub struct TermModel {
    file: Vec<u8>,
    seal: Vec<u8>,
    facts: std::sync::Arc<TermFacts>,
}

impl TermModel {
    /// Read and verify the model file at `model` against the seal bytes `seal`.
    pub fn read(model: &Path, seal: &[u8], reader: &str) -> Result<Self> {
        let file = fs::read(model).with_context(|| format!("read {}", model.display()))?;
        Self::admit(file, model, seal, reader)
    }

    /// Admit the bytes of a model file: they are written to a scratch file, the reader verifies
    /// that, and the scratch file is removed.
    pub fn from_bytes(file: Vec<u8>, seal: &[u8], reader: &str) -> Result<Self> {
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let directory =
            std::env::temp_dir().join(format!("computwin-term-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&directory).context("create a scratch directory for a term model")?;
        let scratch = Scratch(directory);
        let path = scratch.0.join("model.sqlite");
        fs::write(&path, &file).context("write a term model to its scratch file")?;
        Self::admit(file, &path, seal, reader)
    }

    /// `file` holds the bytes of the file at `path`. The reader verifies the file at `path`; the
    /// bytes held here must be the ones it verified.
    fn admit(file: Vec<u8>, path: &Path, seal: &[u8], reader: &str) -> Result<Self> {
        let read = term_model_reader()?(path, seal, reader)?;
        anyhow::ensure!(
            format!("{:x}", Sha256::digest(&file)) == read.sha256,
            "system model integrity mismatch"
        );
        Ok(Self {
            file,
            seal: read.seal,
            facts: std::sync::Arc::new(TermFacts {
                model: read.model,
                checks: read.checks,
                ranges: read.ranges,
                points: read.points,
            }),
        })
    }

    /// The bytes of `model.sqlite`.
    pub fn model_bytes(&self) -> &[u8] {
        &self.file
    }

    /// The canonical bytes of the seal.
    pub fn seal_bytes(&self) -> &[u8] {
        &self.seal
    }

    /// The terms of the model (rows, cells, placement counts) and its decided report rows, read
    /// once when the state was opened.
    pub fn facts(&self) -> &TermFacts {
        &self.facts
    }

    /// The resolver of this model's desired connections, made by the registered factory.
    pub fn resolver(&self) -> Result<Box<dyn fabric_reconcile::term_plan::TermResolver>> {
        let factory = TERM_RESOLVER
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .context("no resolver of term models is registered")?;
        factory(&self.facts)
    }

    /// The name of the design.
    pub fn name(&self) -> String {
        self.facts
            .model
            .root_facts
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }
}

/// The layout of a term state's canonical bytes after the header line: this envelope line, then
/// the bytes of `model.sqlite`, raw.
const TERM_HEAD: &[u8] = br#"{"kind":"term_model","integrity":"#;
impl DesiredState {
    /// The sealed term model.
    pub fn term_model(&self) -> Option<&TermModel> {
        let Self::TermModel(m) = self;
        Some(m)
    }
    /// The name of the design.
    pub fn name(&self) -> String {
        let Self::TermModel(m) = self;
        m.name()
    }
    /// `prefix` then `encode`'s bytes, built in one buffer, with where the document sits in them,
    /// its SHA-256, and whether those document bytes are the ones a decode of this state validated.
    pub(crate) fn encode_after(&self, prefix: &[u8]) -> Result<EncodedState> {
        let Self::TermModel(m) = self;
        Ok(m.encode_after(prefix))
    }
    /// Decode a sealed term model state.
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self> {
        TermModel::decode(bytes).map(Self::TermModel)
    }
}
impl TermModel {
    /// `prefix`, the envelope line, then the file. The state was verified in this process, so the
    /// bytes are proven.
    fn encode_after(&self, prefix: &[u8]) -> EncodedState {
        let mut bytes = Vec::with_capacity(prefix.len() + self.file.len() + self.seal.len() + 96);
        bytes.extend_from_slice(prefix);
        bytes.extend_from_slice(TERM_HEAD);
        bytes.extend_from_slice(&self.seal);
        bytes.extend_from_slice(format!(r#","bytes":{}}}"#, self.file.len()).as_bytes());
        bytes.push(b'\n');
        let start = bytes.len();
        bytes.extend_from_slice(&self.file);
        let range = start..bytes.len();
        EncodedState {
            bytes,
            document: range,
            proven: true,
        }
    }

    /// The exact inverse of [`Self::encode_after`] (without the prefix): the layout is strict, the
    /// seal bytes are canonical, the file is as long as the envelope says, and the reader verifies
    /// the file against the seal.
    fn decode(bytes: &[u8]) -> Result<Self> {
        let rest = bytes
            .strip_prefix(TERM_HEAD)
            .context("not a term model state")?;
        let mut seal =
            serde_json::Deserializer::from_slice(rest).into_iter::<serde::de::IgnoredAny>();
        seal.next()
            .context("the term model state has no seal")?
            .context("the term model seal is not JSON")?;
        let (seal, rest) = rest.split_at(seal.byte_offset());
        let rest = rest
            .strip_prefix(br#","bytes":"#)
            .context("the term model state has no length")?;
        let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
        anyhow::ensure!(
            digits > 0 && (digits == 1 || rest[0] != b'0'),
            "the term model length is not a canonical number"
        );
        let length: usize = std::str::from_utf8(&rest[..digits])?.parse()?;
        let file = rest[digits..]
            .strip_prefix(b"}\n")
            .context("the term model envelope is malformed")?;
        anyhow::ensure!(
            file.len() == length,
            "the term model file is {} bytes where its envelope says {length}",
            file.len()
        );
        let model = Self::from_bytes(file.to_vec(), seal, "a saved desired state")?;
        anyhow::ensure!(
            model.seal == seal,
            "the term model seal is not in its canonical form"
        );
        Ok(model)
    }
}

/// Whether the body of a state blob (after its header line) is a term model state.
pub(crate) fn is_term_body(body: &[u8]) -> bool {
    body.starts_with(TERM_HEAD)
}

/// A state's workspace payload bytes (after any prefix) with the location and digest of the
/// sealed document inside them and the decode proof for exactly those document bytes.
pub(crate) struct EncodedState {
    pub(crate) bytes: Vec<u8>,
    pub(crate) document: std::ops::Range<usize>,
    pub(crate) proven: bool,
}

/// Stage one file beside its destination then atomically replace that file.
/// This does not claim a multi-file workspace/history transaction.
/// Replace `path` with `bytes` atomically and durably: the staged file is
/// synced, renamed over `path`, and the parent directory is synced so the
/// rename itself survives a crash. A newly created parent is also made
/// durable in its own parent. When this returns, the replacement is on
/// disk, so a later write may depend on it (HEAD-desired before the desired
/// model, RT-ARCH-768).
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("snapshot path has no parent")?;
    if !parent.is_dir() {
        fs::create_dir_all(parent)?;
        if let Some(grandparent) = parent.parent() {
            sync_dir(grandparent)?;
        }
    }
    let staged = parent.join(format!(".snapshot-{}", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        durability_observation::record("file-synced", path);
        fs::rename(&staged, path)?;
        durability_observation::record("renamed", path);
        sync_dir(parent)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&staged);
    }
    result
}

/// Flush a directory's entries, so that renames and new files inside it
/// survive a crash. Directories cannot be opened as files on non-Unix
/// targets, which rely on the rename alone.
pub(crate) fn sync_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::File::open(dir)
        .and_then(|directory| directory.sync_all())
        .with_context(|| format!("sync directory {}", dir.display()))?;
    durability_observation::record("dir-synced", dir);
    Ok(())
}

/// Test-only record of the write, sync and rename events above, in order.
/// Its `#[cfg(test)]` items stay after all production code (the RT-ARCH-361
/// scanner reads a file only up to its first `#[cfg(test)]`).
pub(crate) mod durability_observation {
    use std::path::Path;

    #[cfg(not(test))]
    #[inline(always)]
    pub(crate) fn record(_event: &'static str, _path: &Path) {}

    #[cfg(test)]
    pub(crate) fn record(event: &'static str, path: &Path) {
        EVENTS.with(|events| events.borrow_mut().push((event, path.to_path_buf())));
    }

    #[cfg(test)]
    thread_local! {
        static EVENTS: std::cell::RefCell<Vec<(&'static str, std::path::PathBuf)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// The events recorded on this thread while `run` executes.
    #[cfg(test)]
    pub(crate) fn events(run: impl FnOnce()) -> Vec<(&'static str, std::path::PathBuf)> {
        EVENTS.with(|events| events.borrow_mut().clear());
        run();
        EVENTS.with(|events| std::mem::take(&mut *events.borrow_mut()))
    }
}
