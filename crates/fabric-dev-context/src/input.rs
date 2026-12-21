//! Immutable input capture for native loaders, with explicit filesystem roots.

#[cfg(unix)]
mod transfer;
#[cfg(unix)]
pub use transfer::TransferLimits;

use crate::{
    generated::{RtCommonIdentifier, RtDependency},
    resource_policy::ResourcePolicy,
    service::Cancellation,
};
use cap_std::fs::{Dir, OpenOptions};
use fabric_model::source::{SourceDirectory, SourceEntry, SourceKind, SourceReader};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

/// Role in which a native loader consumes a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InputRole {
    /// A referenced catalog document.
    Catalog,
    /// The selected topology document.
    Entry,
    /// A source helper.
    Helper,
}

/// Per-resolution input accounting ceilings.
#[derive(Clone, Copy, Debug)]
pub struct CaptureLimits {
    /// Aggregate unique regular-file bytes, counted once per canonical path.
    pub max_bytes: usize,
    /// File, directory and immediate directory-member records. Also bounds the
    /// number of distinct path spellings used to reach captured sources.
    pub max_records: usize,
}

impl Default for CaptureLimits {
    fn default() -> Self {
        Self {
            max_bytes: 67_108_864,
            max_records: 1_000_000,
        }
    }
}

/// Input failure categories used by the domain service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputErrorKind {
    /// Invalid configuration or a relative/incorrect-kind input path.
    InvalidArgument,
    /// A canonical source lies outside the configured roots.
    RootDenied,
    /// A requested source is missing.
    SourceNotFound,
    /// A previously captured input no longer matches.
    InputChanged,
    /// Input bytes, records, or aliases exceed their limit.
    ResourceLimit,
    /// This input cannot be represented or tracked completely.
    DependencyUntracked,
    /// The owner cancelled the resolution.
    Cancelled,
    /// Other filesystem failure; not a successful empty input.
    ReadFailed,
}

/// A typed failure retaining the input path and an explanatory message.
#[derive(Clone, Debug)]
pub struct InputError {
    /// Failure category; the resolver maps this to its domain-error response.
    pub kind: InputErrorKind,
    /// Input whose access or freshness failed.
    pub path: PathBuf,
    /// Human-readable cause, independent of MCP framing.
    pub message: String,
}

impl std::fmt::Display for InputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:?}: {}: {}",
            self.kind,
            self.path.display(),
            self.message
        )
    }
}
impl std::error::Error for InputError {}

fn error(kind: InputErrorKind, path: &Path, message: impl Into<String>) -> InputError {
    InputError {
        kind,
        path: path.to_path_buf(),
        message: message.into(),
    }
}

fn io_error(path: &Path, cause: io::Error) -> InputError {
    let kind = match cause.kind() {
        io::ErrorKind::NotFound => InputErrorKind::SourceNotFound,
        _ => InputErrorKind::ReadFailed,
    };
    error(kind, path, cause.to_string())
}

fn remaining_allowance(
    maximum: Option<usize>,
    used: usize,
    path: &Path,
) -> Result<Option<usize>, InputError> {
    maximum
        .map(|maximum| {
            maximum.checked_sub(used).ok_or_else(|| {
                error(
                    InputErrorKind::ResourceLimit,
                    path,
                    "captured input allowance exhausted",
                )
            })
        })
        .transpose()
}

fn checked_records(current: usize, additional: usize, path: &Path) -> Result<usize, InputError> {
    current
        .checked_add(additional)
        .filter(|count| u64::try_from(*count).is_ok_and(|count| count <= 9_007_199_254_740_991))
        .ok_or_else(|| {
            error(
                InputErrorKind::ResourceLimit,
                path,
                "captured record count is not representable",
            )
        })
}

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn uri(path: &Path) -> Result<String, InputError> {
    crate::file_uri::encode(path).map_err(|_| {
        error(
            InputErrorKind::DependencyUntracked,
            path,
            "path has no absolute file URI",
        )
    })
}

struct Root {
    path: PathBuf,
    dir: Dir,
    device: u64,
    inode: u64,
}

/// A trusted root's canonical path and the identity of the directory it
/// named when it was opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootIdentity {
    /// Canonical absolute path.
    pub path: PathBuf,
    /// Device of the opened directory.
    pub device: u64,
    /// Inode of the opened directory.
    pub inode: u64,
}

/// Canonicalize, dedupe and open absolute roots. The identity is read from
/// the opened handle, so it names the directory the handle reads.
fn open_roots(roots: &[PathBuf]) -> Result<Vec<Root>, InputError> {
    use std::os::unix::fs::MetadataExt;
    let mut unique = BTreeSet::new();
    for root in roots {
        if !root.is_absolute() {
            return Err(error(
                InputErrorKind::InvalidArgument,
                root,
                "root must be absolute",
            ));
        }
        unique.insert(std::fs::canonicalize(root).map_err(|e| io_error(root, e))?);
    }
    unique
        .into_iter()
        .map(|path| {
            use std::os::unix::fs::OpenOptionsExt;
            let file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
                .open(&path)
                .map_err(|e| io_error(&path, e))?;
            let metadata = file.metadata().map_err(|e| io_error(&path, e))?;
            Ok(Root {
                device: metadata.dev(),
                inode: metadata.ino(),
                dir: Dir::from_std_file(file),
                path,
            })
        })
        .collect()
}

struct Heap(Option<u64>);
impl Default for Heap {
    fn default() -> Self {
        Self(Some(0))
    }
}
impl Heap {
    fn add(&mut self, bytes: usize) {
        self.0 = self
            .0
            .and_then(|total| total.checked_add(u64::try_from(bytes).ok()?));
    }
    fn vec<T>(&mut self, capacity: usize) {
        match capacity.checked_mul(std::mem::size_of::<T>()) {
            Some(bytes) => self.add(bytes),
            None => self.0 = None,
        }
    }
}

/// `Arc<[T]>` allocation: two counters plus `len` elements, padded.
pub fn arc_heap_bytes(element: usize, len: usize) -> usize {
    let counters = 2 * std::mem::size_of::<usize>();
    let bytes = element.saturating_mul(len).saturating_add(counters);
    bytes.div_ceil(std::mem::align_of::<usize>()) * std::mem::align_of::<usize>()
}

/// Upper bound of a std `BTreeMap<K, V>` with `len` entries (B = 6).
/// Every node but the root holds at least 5 entries, so there are at most
/// `len / 5 + 1` nodes. None is larger than an internal node: a parent
/// pointer, two `u16` indices, 11 keys, 11 values and 12 edges, plus
/// alignment padding.
pub fn btree_heap_bound<K, V>(len: usize) -> usize {
    use std::mem::size_of;
    if len == 0 {
        return 0;
    }
    let pointer = size_of::<usize>();
    let node = (pointer + 4 + 11 * (size_of::<K>() + size_of::<V>()) + 12 * pointer).div_ceil(16)
        * 16
        + 16;
    (len / 5 + 1).saturating_mul(node)
}

/// Pin trusted roots once: their canonical paths and directory identities.
/// Captures taken later must report the same identities.
pub fn pin_roots(roots: &[PathBuf]) -> Result<Vec<RootIdentity>, InputError> {
    Ok(open_roots(roots)?.iter().map(Root::identity).collect())
}

impl Root {
    fn identity(&self) -> RootIdentity {
        RootIdentity {
            path: self.path.clone(),
            device: self.device,
            inode: self.inode,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Binding {
    canonical: PathBuf,
    kind: SourceKind,
}

struct Resolved {
    binding: Binding,
    root: usize,
    relative: PathBuf,
}

struct CapturedFile {
    bytes: Arc<[u8]>,
    sha256: String,
    uri: String,
    roles: BTreeSet<InputRole>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Member {
    name: String,
    kind: &'static str,
    // These facts influence traversal even for symlinks to non-YAML files.
    target_uri: Option<String>,
    target_kind: &'static str,
}

struct CapturedDirectory {
    members: Vec<Member>,
    sha256: String,
    uri: String,
}

/// One resolution attempt's exact consumed bytes, memberships and path bindings.
///
/// All paths are absolute. Roots are canonicalized once per attempt. Content
/// opens are relative to capability directory handles, so a concurrent symlink
/// substitution cannot redirect a content read outside its authorized root.
/// Publication still requires successful native loading and `verify_unchanged`;
/// this reader alone does not prove that every native read path was instrumented.
pub struct InputCapture {
    roots: Vec<Root>,
    limits: CaptureLimits,
    resource_policy: ResourcePolicy,
    cancel: Cancellation,
    files: BTreeMap<PathBuf, CapturedFile>,
    directories: BTreeMap<PathBuf, CapturedDirectory>,
    bindings: BTreeMap<PathBuf, Binding>,
    bytes: usize,
    records: usize,
    failure: Option<InputError>,
}

impl InputCapture {
    /// Construct a capture attempt for explicit absolute allowed directories.
    pub fn new(roots: &[PathBuf], limits: CaptureLimits) -> Result<Self, InputError> {
        Self::with_cancellation(roots, limits, Cancellation::default())
    }

    /// Construct a capture attempt with cooperative operation cancellation.
    pub fn with_cancellation(
        roots: &[PathBuf],
        limits: CaptureLimits,
        cancel: Cancellation,
    ) -> Result<Self, InputError> {
        Self::with_resource_policy(roots, limits, ResourcePolicy::Enforced, cancel)
    }

    /// Construct a capture with the owner's immutable resource policy.
    /// The policy never changes allowed roots or freshness requirements.
    pub fn with_resource_policy(
        roots: &[PathBuf],
        limits: CaptureLimits,
        resource_policy: ResourcePolicy,
        cancel: Cancellation,
    ) -> Result<Self, InputError> {
        if roots.is_empty()
            || limits.max_bytes == 0
            || limits.max_records == 0
            || limits.max_bytes as u64 > 9_007_199_254_740_991
            || limits.max_records as u64 > 9_007_199_254_740_991
        {
            return Err(error(
                InputErrorKind::InvalidArgument,
                Path::new(""),
                "nonempty roots and positive safe limits are required",
            ));
        }
        let roots = open_roots(roots)?;
        Ok(Self {
            roots,
            limits,
            resource_policy,
            cancel,
            files: BTreeMap::new(),
            directories: BTreeMap::new(),
            bindings: BTreeMap::new(),
            bytes: 0,
            records: 0,
            failure: None,
        })
    }

    /// Borrow a native-loader reader, assigning the given role to file reads.
    pub fn reader(&mut self, role: InputRole) -> CaptureReader<'_> {
        CaptureReader {
            capture: self,
            role,
        }
    }

    /// The first failed read, if any. Native adapters use this to retain typed
    /// input failures after a native evaluator has rendered its own error text.
    pub fn failure(&self) -> Option<&InputError> {
        self.failure.as_ref()
    }

    /// Canonical allowed directories fixed when this attempt was constructed.
    pub fn allowed_roots(&self) -> Vec<PathBuf> {
        self.roots.iter().map(|root| root.path.clone()).collect()
    }

    /// The canonical path and opened directory identity of each root.
    pub fn root_identities(&self) -> Vec<RootIdentity> {
        self.roots.iter().map(Root::identity).collect()
    }

    /// An upper bound of the heap this capture retains, for owners that cache
    /// it. Exact for vectors, strings, paths and `Arc` payloads (with their
    /// counters) and for the cancellation token; each `BTreeMap`/`BTreeSet`
    /// is bounded by [`btree_heap_bound`]. `None` if the bound overflows.
    pub fn retained_heap_bytes(&self) -> Option<u64> {
        let mut total = Heap::default();
        total.vec::<Root>(self.roots.capacity());
        for root in &self.roots {
            total.add(root.path.capacity());
        }
        total.add(self.cancel.retained_heap_bytes());
        total.add(btree_heap_bound::<PathBuf, CapturedFile>(self.files.len()));
        for (path, file) in &self.files {
            total.add(path.capacity());
            total.add(arc_heap_bytes(1, file.bytes.len()));
            total.add(file.sha256.capacity());
            total.add(file.uri.capacity());
            total.add(btree_heap_bound::<InputRole, ()>(file.roles.len()));
        }
        total.add(btree_heap_bound::<PathBuf, CapturedDirectory>(
            self.directories.len(),
        ));
        for (path, directory) in &self.directories {
            total.add(path.capacity());
            total.vec::<Member>(directory.members.capacity());
            for member in &directory.members {
                total.add(member.name.capacity());
                total.add(member.target_uri.as_ref().map_or(0, String::capacity));
            }
            total.add(directory.sha256.capacity());
            total.add(directory.uri.capacity());
        }
        total.add(btree_heap_bound::<PathBuf, Binding>(self.bindings.len()));
        for (path, binding) in &self.bindings {
            total.add(path.capacity());
            total.add(binding.canonical.capacity());
        }
        if let Some(failure) = &self.failure {
            total.add(failure.path.capacity());
            total.add(failure.message.capacity());
        }
        total.0
    }

    /// Capture a declared reference before choosing the native import path.
    /// File references retain bytes even when native catalog interpretation
    /// ignores their contents; they remain authored resolution dependencies.
    pub fn read_kind(&mut self, path: &Path, role: InputRole) -> Result<SourceKind, InputError> {
        let result = (|| {
            let kind = if let Some(binding) = self.bindings.get(path) {
                binding.kind
            } else {
                self.resolve(path)?.binding.kind
            };
            match kind {
                SourceKind::File => {
                    self.read_file(path, role)?;
                }
                SourceKind::Directory => {
                    self.read_directory(path)?;
                }
                SourceKind::Other => {
                    return Err(error(
                        InputErrorKind::DependencyUntracked,
                        path,
                        "reference is not a regular file or directory",
                    ))
                }
            }
            Ok(kind)
        })();
        if let Err(error) = &result {
            self.failure.get_or_insert_with(|| error.clone());
        }
        result
    }

    fn checkpoint(&self, path: &Path) -> Result<(), InputError> {
        if self.cancel.is_cancelled() {
            Err(error(
                InputErrorKind::Cancelled,
                path,
                "input capture cancelled",
            ))
        } else if let Some(failure) = &self.failure {
            Err(failure.clone())
        } else {
            Ok(())
        }
    }

    fn resolve(&self, path: &Path) -> Result<Resolved, InputError> {
        self.checkpoint(path)?;
        if !path.is_absolute() {
            return Err(error(
                InputErrorKind::InvalidArgument,
                path,
                "input path must be absolute",
            ));
        }
        // Canonicalization inspects path metadata only. All content opens below
        // use a confined Dir even if the path changes after this check.
        let canonical = std::fs::canonicalize(path).map_err(|e| io_error(path, e))?;
        let (root, allowed) = self
            .roots
            .iter()
            .enumerate()
            .rev()
            .find(|(_, root)| canonical.starts_with(&root.path))
            .ok_or_else(|| {
                error(
                    InputErrorKind::RootDenied,
                    path,
                    "resolved source is outside allowed roots",
                )
            })?;
        let relative = canonical.strip_prefix(&allowed.path).unwrap();
        let relative = if relative.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            relative.to_path_buf()
        };
        let metadata = allowed
            .dir
            .metadata(&relative)
            .map_err(|e| io_error(path, e))?;
        let kind = if metadata.is_file() {
            SourceKind::File
        } else if metadata.is_dir() {
            SourceKind::Directory
        } else {
            SourceKind::Other
        };
        Ok(Resolved {
            binding: Binding { canonical, kind },
            root,
            relative,
        })
    }

    fn remember(&mut self, path: &Path, binding: Binding) -> Result<(), InputError> {
        if let Some(previous) = self.bindings.get(path) {
            if previous != &binding {
                return Err(error(
                    InputErrorKind::InputChanged,
                    path,
                    "path binding changed during capture",
                ));
            }
        } else {
            if self
                .resource_policy
                .allowance(self.limits.max_records)
                .is_some_and(|maximum| self.bindings.len() >= maximum)
            {
                return Err(error(
                    InputErrorKind::ResourceLimit,
                    path,
                    "too many input path aliases",
                ));
            }
            checked_records(self.bindings.len(), 1, path)?;
            self.bindings.insert(path.to_path_buf(), binding);
        }
        Ok(())
    }

    /// Open one captured regular file and pass its bytes to `sink` in bounded
    /// chunks. Returns the total length. Root confinement, the non-blocking
    /// open, the regular-file checks, the byte ceiling and cancellation are
    /// shared by capture reads and freshness rechecks.
    fn stream_content(
        &self,
        source: &Resolved,
        max_bytes: Option<usize>,
        mut sink: impl FnMut(&[u8]) -> Result<(), InputError>,
    ) -> Result<usize, InputError> {
        let path = &source.binding.canonical;
        if source.binding.kind != SourceKind::File {
            return Err(error(
                InputErrorKind::DependencyUntracked,
                path,
                "only regular files can be captured",
            ));
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            // Do not block if a regular file is replaced with a FIFO between
            // metadata and open. The opened handle is checked again below.
            options.custom_flags(libc::O_NONBLOCK);
        }
        let mut file = self.roots[source.root]
            .dir
            .open_with(&source.relative, &options)
            .map_err(|e| io_error(path, e))?;
        let metadata = file.metadata().map_err(|e| io_error(path, e))?;
        if !metadata.is_file() {
            return Err(error(
                InputErrorKind::DependencyUntracked,
                path,
                "opened source is not a regular file",
            ));
        }
        if max_bytes.is_some_and(|maximum| metadata.len() > maximum as u64) {
            return Err(error(
                InputErrorKind::ResourceLimit,
                path,
                "captured input byte ceiling exceeded",
            ));
        }
        let mut total = 0usize;
        let mut buffer = [0; 64 * 1024];
        loop {
            self.checkpoint(path)?;
            let remaining = remaining_allowance(max_bytes, total, path)?;
            let probe_bytes = remaining.map_or(buffer.len(), |remaining| {
                buffer.len().min(remaining.saturating_add(1))
            });
            let count = file
                .read(&mut buffer[..probe_bytes])
                .map_err(|e| io_error(path, e))?;
            if count == 0 {
                break;
            }
            if remaining.is_some_and(|remaining| count > remaining) {
                return Err(error(
                    InputErrorKind::ResourceLimit,
                    path,
                    "captured input byte ceiling exceeded",
                ));
            }
            total = total.checked_add(count).ok_or_else(|| {
                error(
                    InputErrorKind::ResourceLimit,
                    path,
                    "captured input byte count overflow",
                )
            })?;
            sink(&buffer[..count])?;
        }
        Ok(total)
    }

    fn read_content(
        &self,
        source: &Resolved,
        max_bytes: Option<usize>,
    ) -> Result<Arc<[u8]>, InputError> {
        let path = &source.binding.canonical;
        let mut bytes = Vec::new();
        self.stream_content(source, max_bytes, |chunk| {
            bytes.try_reserve(chunk.len()).map_err(|_| {
                error(
                    InputErrorKind::ResourceLimit,
                    path,
                    "cannot allocate captured input",
                )
            })?;
            bytes.extend_from_slice(chunk);
            Ok(())
        })?;
        Ok(Arc::from(bytes))
    }

    /// Digest one captured file without retaining its contents (RT-ARCH-149).
    /// Freshness rechecks compare this with the captured digest.
    fn digest_content(
        &self,
        source: &Resolved,
        max_bytes: Option<usize>,
    ) -> Result<String, InputError> {
        let mut hasher = Sha256::new();
        self.stream_content(source, max_bytes, |chunk| {
            hasher.update(chunk);
            Ok(())
        })?;
        Ok(format!("sha256:{:x}", hasher.finalize()))
    }

    /// Return the first captured byte value, including on subsequent reads
    /// after a file is edited or removed. Publication checks freshness separately.
    pub fn read_file(&mut self, path: &Path, role: InputRole) -> Result<Arc<[u8]>, InputError> {
        let result = self.read_file_impl(path, role);
        if let Err(error) = &result {
            self.failure.get_or_insert_with(|| error.clone());
        }
        result
    }

    /// Capture an optional companion. An absent file supplies no evidence;
    /// an existing companion is held to the same freshness and roots.
    pub(crate) fn read_optional_file(
        &mut self,
        path: &Path,
        role: InputRole,
    ) -> Result<Option<Arc<[u8]>>, InputError> {
        match self.read_file_impl(path, role) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind == InputErrorKind::SourceNotFound => Ok(None),
            Err(error) => {
                self.failure.get_or_insert_with(|| error.clone());
                Err(error)
            }
        }
    }

    fn read_file_impl(&mut self, path: &Path, role: InputRole) -> Result<Arc<[u8]>, InputError> {
        self.checkpoint(path)?;
        if let Some(binding) = self.bindings.get(path) {
            if let Some(file) = self.files.get_mut(&binding.canonical) {
                file.roles.insert(role);
                return Ok(file.bytes.clone());
            }
        }
        let source = self.resolve(path)?;
        self.remember(path, source.binding.clone())?;
        if let Some(file) = self.files.get_mut(&source.binding.canonical) {
            file.roles.insert(role);
            return Ok(file.bytes.clone());
        }
        if self
            .resource_policy
            .allowance(self.limits.max_records)
            .is_some_and(|maximum| self.records >= maximum)
        {
            return Err(error(
                InputErrorKind::ResourceLimit,
                path,
                "captured record ceiling exceeded",
            ));
        }
        let records = checked_records(self.records, 1, path)?;
        let remaining = remaining_allowance(
            self.resource_policy.allowance(self.limits.max_bytes),
            self.bytes,
            path,
        )?;
        let bytes = self.read_content(&source, remaining)?;
        let total_bytes = self.bytes.checked_add(bytes.len()).ok_or_else(|| {
            error(
                InputErrorKind::ResourceLimit,
                path,
                "captured input byte count overflow",
            )
        })?;
        let file = CapturedFile {
            sha256: digest(&bytes),
            uri: uri(&source.binding.canonical)?,
            roles: BTreeSet::from([role]),
            bytes: bytes.clone(),
        };
        self.files.insert(source.binding.canonical, file);
        self.bytes = total_bytes;
        self.records = records;
        Ok(bytes)
    }

    fn members(
        &self,
        source: &Resolved,
        maximum: Option<usize>,
    ) -> Result<Vec<Member>, InputError> {
        let path = &source.binding.canonical;
        if source.binding.kind != SourceKind::Directory {
            return Err(error(
                InputErrorKind::InvalidArgument,
                path,
                "catalog source must be a directory",
            ));
        }
        let mut members = Vec::new();
        for entry in self.roots[source.root]
            .dir
            .read_dir(&source.relative)
            .map_err(|e| io_error(path, e))?
        {
            self.checkpoint(path)?;
            if maximum.is_some_and(|maximum| members.len() >= maximum) {
                return Err(error(
                    InputErrorKind::ResourceLimit,
                    path,
                    "captured directory-entry ceiling exceeded",
                ));
            }
            checked_records(members.len(), 1, path)?;
            let entry = entry.map_err(|e| io_error(path, e))?;
            let name = member_name(entry.file_name(), path)?;
            let kind = entry.file_type().map_err(|e| io_error(path, e))?;
            let (kind, target_kind, target_uri) = if kind.is_symlink() {
                let target = self.resolve(&path.join(&name)).map_err(|cause| {
                    if cause.kind == InputErrorKind::SourceNotFound {
                        error(
                            InputErrorKind::DependencyUntracked,
                            &path.join(&name),
                            "dangling symlink traversal cannot be captured by this reader",
                        )
                    } else {
                        cause
                    }
                })?;
                (
                    "symlink",
                    kind_name(target.binding.kind),
                    Some(uri(&target.binding.canonical)?),
                )
            } else if kind.is_file() {
                ("file", "file", None)
            } else if kind.is_dir() {
                ("directory", "directory", None)
            } else {
                ("other", "other", None)
            };
            members.try_reserve(1).map_err(|_| {
                error(
                    InputErrorKind::ResourceLimit,
                    path,
                    "cannot allocate captured directory member",
                )
            })?;
            members.push(Member {
                name,
                kind,
                target_kind,
                target_uri,
            });
        }
        members.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
        Ok(members)
    }

    fn directory_value(path: &Path, captured: &CapturedDirectory) -> SourceDirectory {
        SourceDirectory {
            identity: path.to_path_buf(),
            entries: captured
                .members
                .iter()
                .map(|member| SourceEntry {
                    name: member.name.clone().into(),
                    kind: match member.target_kind {
                        "file" => SourceKind::File,
                        "directory" => SourceKind::Directory,
                        _ => SourceKind::Other,
                    },
                })
                .collect(),
        }
    }

    /// Return one immutable immediate directory listing, recording link targets
    /// as well as names/kinds because links can change native traversal.
    pub fn read_directory(&mut self, path: &Path) -> Result<SourceDirectory, InputError> {
        let result = self.read_directory_impl(path);
        if let Err(error) = &result {
            self.failure.get_or_insert_with(|| error.clone());
        }
        result
    }

    fn read_directory_impl(&mut self, path: &Path) -> Result<SourceDirectory, InputError> {
        self.checkpoint(path)?;
        if let Some(binding) = self.bindings.get(path) {
            if let Some(directory) = self.directories.get(&binding.canonical) {
                return Ok(Self::directory_value(&binding.canonical, directory));
            }
        }
        let source = self.resolve(path)?;
        self.remember(path, source.binding.clone())?;
        if let Some(directory) = self.directories.get(&source.binding.canonical) {
            return Ok(Self::directory_value(&source.binding.canonical, directory));
        }
        if self
            .resource_policy
            .allowance(self.limits.max_records)
            .is_some_and(|maximum| self.records >= maximum)
        {
            return Err(error(
                InputErrorKind::ResourceLimit,
                path,
                "captured record ceiling exceeded",
            ));
        }
        let records = checked_records(self.records, 1, path)?;
        let remaining = remaining_allowance(
            self.resource_policy.allowance(self.limits.max_records),
            records,
            path,
        )?;
        let members = self.members(&source, remaining)?;
        let records = checked_records(records, members.len(), path)?;
        let directory = CapturedDirectory {
            sha256: digest(&serde_json::to_vec(&members).unwrap()),
            uri: uri(&source.binding.canonical)?,
            members,
        };
        let result = Self::directory_value(&source.binding.canonical, &directory);
        self.records = records;
        self.directories.insert(source.binding.canonical, directory);
        Ok(result)
    }

    /// Check captured paths, bytes and memberships against a newly opened view
    /// of the allowed roots. This does not mutate any captured value. A caller
    /// may retry the entire native resolution once after `InputChanged`.
    /// Any earlier read failure invalidates the attempt, even if a caller
    /// ignored that failure; a partial closure cannot pass publication checks.
    pub fn verify_unchanged(&self) -> Result<(), InputError> {
        self.verify_unchanged_with_cancellation(self.cancel.clone())
    }

    /// Recheck the same immutable closure with a later operation's cancellation
    /// token. A completed resolution's token does not control subsequent queries.
    /// Sticky capture failures still invalidate the closure.
    pub fn verify_unchanged_with_cancellation(
        &self,
        cancel: Cancellation,
    ) -> Result<(), InputError> {
        self.recheck(cancel, true)
    }

    /// Recheck roots, path bindings, regular-file lengths and directory
    /// membership without reading file content (RT-ARCH-761). A strict query
    /// runs this before its projection and the content recheck after it;
    /// a same-length edit is caught only by the latter.
    pub fn verify_structure_with_cancellation(
        &self,
        cancel: Cancellation,
    ) -> Result<(), InputError> {
        self.recheck(cancel, false)
    }

    fn recheck(&self, cancel: Cancellation, content: bool) -> Result<(), InputError> {
        if cancel.is_cancelled() {
            return Err(error(
                InputErrorKind::Cancelled,
                Path::new(""),
                "operation cancelled",
            ));
        }
        if let Some(failure) = &self.failure {
            return Err(failure.clone());
        }
        let changed = |path: &Path, cause: InputError| {
            if cause.kind == InputErrorKind::Cancelled {
                cause
            } else {
                error(
                    InputErrorKind::InputChanged,
                    path,
                    "captured input is missing, inaccessible or changed",
                )
            }
        };
        let paths = self.allowed_roots();
        let fresh = Self::with_resource_policy(&paths, self.limits, self.resource_policy, cancel)
            .map_err(|e| changed(&e.path.clone(), e))?;
        // A same-content replacement is a different root, and a root that
        // now resolves to another root collapses the set: compare the whole
        // list of canonical paths and directory identities.
        if fresh.root_identities() != self.root_identities() {
            let path = self
                .roots
                .iter()
                .find(|captured| {
                    !fresh.roots.iter().any(|current| {
                        (&current.path, current.device, current.inode)
                            == (&captured.path, captured.device, captured.inode)
                    })
                })
                .map_or_else(PathBuf::new, |captured| captured.path.clone());
            return Err(error(
                InputErrorKind::InputChanged,
                &path,
                "captured root directory was replaced",
            ));
        }
        for (path, expected) in &self.bindings {
            let actual = fresh.resolve(path).map_err(|e| changed(path, e))?;
            if actual.binding != *expected {
                return Err(error(
                    InputErrorKind::InputChanged,
                    path,
                    "captured path binding changed",
                ));
            }
        }
        for (path, file) in &self.files {
            let source = fresh.resolve(path).map_err(|e| changed(path, e))?;
            if !content {
                let length = fresh.roots[source.root]
                    .dir
                    .metadata(&source.relative)
                    .map_err(|e| changed(path, io_error(path, e)))?;
                if !length.is_file() || length.len() != file.bytes.len() as u64 {
                    return Err(error(
                        InputErrorKind::InputChanged,
                        path,
                        "captured file length changed",
                    ));
                }
                continue;
            }
            // Stream the digest: a recheck never buffers the file again.
            let current = fresh
                .digest_content(&source, Some(file.bytes.len()))
                .map_err(|e| changed(path, e))?;
            if current != file.sha256 {
                return Err(error(
                    InputErrorKind::InputChanged,
                    path,
                    "captured file bytes changed",
                ));
            }
        }
        for (path, directory) in &self.directories {
            let source = fresh.resolve(path).map_err(|e| changed(path, e))?;
            let members = fresh
                .members(&source, Some(directory.members.len()))
                .map_err(|e| changed(path, e))?;
            if members != directory.members {
                return Err(error(
                    InputErrorKind::InputChanged,
                    path,
                    "captured directory membership changed",
                ));
            }
        }
        Ok(())
    }

    fn record_values(&self) -> impl Iterator<Item = Value> + '_ {
        self.files.values().map(|file| {
            json!({"kind":"file", "uri":file.uri, "sha256":file.sha256, "bytes":file.bytes.len().to_string(), "roles":file.roles})
        }).chain(self.directories.values().flat_map(|directory| {
            std::iter::once(json!({"kind":"directory", "uri":directory.uri, "membership_sha256":directory.sha256, "entry_count":directory.members.len()}))
                .chain(directory.members.iter().map(|member| {
                    json!({"kind":"directory_entry", "directory_uri":directory.uri, "membership_sha256":directory.sha256, "name":member.name, "entry_kind":member.kind})
                }))
        }))
    }

    fn records_value(&self) -> Vec<Value> {
        self.record_values().collect()
    }

    fn binding_values(&self) -> impl Iterator<Item = Value> + '_ {
        self.bindings.iter().map(|(path, binding)| {
            json!({
                "requested_uri": uri(path).expect("captured absolute path"),
                "canonical_uri": uri(&binding.canonical).expect("captured absolute path"),
                "kind": kind_name(binding.kind),
            })
        })
    }

    /// Captured dependency records for later canonical paging. This is the
    /// finite captured closure, not proof of freshness or complete native I/O.
    pub fn dependencies(&self) -> Vec<RtDependency> {
        self.dependencies_iter().collect()
    }

    /// Stream captured records so query admission does not first clone the closure.
    pub(crate) fn dependencies_iter(&self) -> impl Iterator<Item = RtDependency> + '_ {
        self.record_values().map(|value| {
            serde_json::from_value(value).expect("capture emits generated dependency shapes")
        })
    }

    /// Deterministic digest of this input closure, including alias bindings.
    /// A full snapshot fingerprint must additionally bind engine/build, built-in
    /// catalog and normalized semantic options; this is not that fingerprint.
    pub fn input_digest(&self) -> String {
        let bindings: Vec<_> = self.binding_values().collect();
        digest(
            &serde_json::to_vec(
                &json!({"capture_version":1,"records":self.records_value(),"bindings":bindings}),
            )
            .unwrap(),
        )
    }
}

fn kind_name(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::File => "file",
        SourceKind::Directory => "directory",
        SourceKind::Other => "other",
    }
}

fn member_name(name: std::ffi::OsString, path: &Path) -> Result<String, InputError> {
    let name = name.into_string().map_err(|_| {
        error(
            InputErrorKind::DependencyUntracked,
            path,
            "directory name is not UTF-8",
        )
    })?;
    let identifier: RtCommonIdentifier = name.parse().map_err(|_| {
        error(
            InputErrorKind::DependencyUntracked,
            path,
            "directory name cannot be represented by the v1 identifier contract",
        )
    })?;
    Ok(identifier.into())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};

    #[test]
    fn non_utf8_member_names_cannot_be_silently_replaced() {
        assert_eq!(
            member_name(OsString::from_vec(vec![0xff]), Path::new("/catalog"))
                .unwrap_err()
                .kind,
            InputErrorKind::DependencyUntracked
        );
    }
}

/// Native reader borrowing an attempt and assigning roles to consumed files.
pub struct CaptureReader<'a> {
    capture: &'a mut InputCapture,
    role: InputRole,
}

impl SourceReader for CaptureReader<'_> {
    type Error = InputError;
    fn read_kind(&mut self, path: &Path) -> Result<SourceKind, Self::Error> {
        self.capture.read_kind(path, self.role)
    }
    fn read_file(&mut self, path: &Path) -> Result<Arc<[u8]>, Self::Error> {
        self.capture.read_file(path, self.role)
    }
    fn read_directory(&mut self, path: &Path) -> Result<SourceDirectory, Self::Error> {
        self.capture.read_directory(path)
    }
}
