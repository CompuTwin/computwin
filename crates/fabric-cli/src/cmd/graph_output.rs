use super::*;
use fabric_graph::{GraphArtifactSnapshot, GraphArtifactSnapshotEntry};

/// Reconstruct a graph output from lexical components before any final-name
/// metadata lookup or removal. On Unix, a trailing separator can otherwise
/// cause no-follow metadata operations to resolve a directory symlink's
/// target instead of the symlink itself.
pub(super) fn normalized_graph_output_path(output: &Path) -> PathBuf {
    output.components().collect()
}

fn reject_graph_output_symlink(output: &Path) -> Result<()> {
    match std::fs::symlink_metadata(output) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            anyhow::bail!("graph output '{}' may not be a symlink", output.display())
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error)
            .with_context(|| format!("Failed to preflight graph output {}", output.display())),
    }
}

// fabric-graph owns the GraphIR entries (fabric_graph::is_graph_format_entry,
// one registry per format version). This list adds only the entries the CLI,
// engine and trust layers write beside a graph; anything else fails closed.
fn recognized_computwin_graph_directory(relative_path: &Path) -> bool {
    relative_path.to_str().is_some_and(|path| {
        fabric_graph::GRAPH_FORMAT_DIRECTORIES.contains(&path) || path == "trust"
    })
}

fn recognized_computwin_graph_file(relative_path: &Path) -> bool {
    relative_path
        .to_str()
        .is_some_and(|path| fabric_graph::GRAPH_FORMAT_FILES.contains(&path))
        || matches!(
            relative_path.to_str(),
            Some(
                "model.sqlite"
                    | "trust/model.sqlite.json"
                    | "elaboration-evidence.json"
                    | "lower.receipt.json"
                    | "trust/authority.json"
                    | fabric_trust::native_certificate::NATIVE_CERTIFICATE_PATH
                    | "trust/resolved-design.json"
                    | "trust/validation-receipt.json"
                    | "trust/source-intent.json"
                    | "trust/fabric-def.json"
                    | "trust/effective-catalog.json"
                    | "trust/resolved-expansion.json"
            )
        )
}

fn reject_broad_graph_output_target(output: &Path) -> Result<()> {
    let canonical_output = output.canonicalize().with_context(|| {
        format!(
            "Failed to resolve existing graph output {}",
            output.display()
        )
    })?;
    let current_directory = std::env::current_dir()
        .context("Failed to resolve the current working directory")?
        .canonicalize()
        .context("Failed to canonicalize the current working directory")?;
    if current_directory.starts_with(&canonical_output) {
        anyhow::bail!(
            "refusing broad graph output target '{}': it contains the current working directory",
            output.display()
        );
    }
    Ok(())
}

pub(super) fn preflight_graph_output_replacement(output: &Path) -> Result<Option<ExistingOutput>> {
    reject_graph_output_symlink(output)?;
    let metadata = match std::fs::symlink_metadata(output) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Failed to preflight graph output {}", output.display()));
        }
    };
    reject_broad_graph_output_target(output)?;
    anyhow::ensure!(
        metadata.is_dir(),
        "existing graph output '{}' is not a valid CompuTwin graph and will not be replaced",
        output.display()
    );
    if output.join("model.sqlite").exists() && !output.join("meta.json").exists() {
        let snapshot = normalized_output_snapshot(output).with_context(|| format!(
            "existing graph output '{}' is not a valid CompuTwin graph and will not be replaced", output.display()
        ))?;
        return Ok(Some(ExistingOutput::Model(snapshot)));
    }
    let graph = FabricGraph::open(output).with_context(|| {
        format!(
            "existing graph output '{}' is not a valid CompuTwin graph and will not be replaced",
            output.display()
        )
    })?;
    for entry in graph.artifact_snapshot().entries() {
        let recognized = match entry {
            fabric_graph::GraphArtifactSnapshotEntry::File(_) => {
                recognized_computwin_graph_file(entry.relative_path())
            }
            fabric_graph::GraphArtifactSnapshotEntry::Directory { .. } => {
                recognized_computwin_graph_directory(entry.relative_path())
            }
            fabric_graph::GraphArtifactSnapshotEntry::Unsupported { .. } => false,
        };
        anyhow::ensure!(
            recognized,
            "existing CompuTwin graph '{}' contains unrecognized entry '{}' and will not be replaced",
            output.display(),
            entry.relative_path().display()
        );
    }
    graph
        .verify_retained_files_unchanged()
        .context("existing CompuTwin graph changed during replacement preflight")?;
    graph
        .artifact_snapshot()
        .verify_live_paths(output, |_| false)
        .context("existing CompuTwin graph inventory changed during replacement preflight")?;
    Ok(Some(ExistingOutput::Graph(graph)))
}

/// What a build output that already exists is: a CompuTwin graph, or a sealed term model
/// (RT-ARCH-814 step 7z).
pub(super) enum ExistingOutput {
    Graph(FabricGraph),
    Model(GraphArtifactSnapshot),
}

/// The files every model build publishes. Checked authority and requested elaboration
/// evidence have their own records.
pub(super) const MODEL_OUTPUT_FILES: [&str; 3] = [
    "model.sqlite",
    "trust/model.sqlite.json",
    "trust/authority.json",
];
pub(super) const MODEL_OUTPUT_EVIDENCE: &str = "elaboration-evidence.json";

/// Retain the verified model and every owned sidecar through replacement and cleanup.
fn normalized_output_snapshot(directory: &Path) -> Result<GraphArtifactSnapshot> {
    let snapshot = GraphArtifactSnapshot::capture(directory)?;
    let certificate = Path::new(fabric_trust::native_certificate::NATIVE_CERTIFICATE_PATH);
    let mut has_certificate = false;
    for entry in snapshot.entries() {
        let path = entry.relative_path();
        let allowed = match entry {
            GraphArtifactSnapshotEntry::Directory { .. } => path == Path::new("trust"),
            GraphArtifactSnapshotEntry::File(_) if path == certificate => {
                has_certificate = true;
                true
            }
            GraphArtifactSnapshotEntry::File(_) => MODEL_OUTPUT_FILES
                .iter()
                .chain([
                    &MODEL_OUTPUT_EVIDENCE,
                    &crate::survivability::CERTIFICATE_PATH,
                ])
                .any(|name| path == Path::new(name)),
            _ => false,
        };
        anyhow::ensure!(allowed, "unrecognized entry '{}'", path.display());
    }
    anyhow::ensure!(
        MODEL_OUTPUT_FILES
            .iter()
            .all(|file| directory.join(file).is_file()),
        "incomplete normalized model"
    );
    let has_proof = directory
        .join(crate::survivability::CERTIFICATE_PATH)
        .try_exists()?;
    let (seal, db) = crate::term_graph::verify_model_pair_with(
        directory,
        "replace",
        fabric_engine::model_store::physical::open_sealed,
    )?;
    anyhow::ensure!(seal.graph.is_none(), "incomplete legacy graph archive");
    let checked = claims_checked(directory, &seal)?;
    anyhow::ensure!(
        has_certificate == checked,
        "the certificate does not match the saved authority record"
    );
    if checked || has_proof {
        let stored = fabric_engine::model_store::physical::load_for_graph(&db)?;
        if checked {
            admit_certificate(
                directory,
                &seal,
                &read_certificate(directory)?,
                &stored,
                None,
            )?;
        }
        if has_proof {
            anyhow::ensure!(
                crate::survivability::requested(&stored),
                "survivability certificate has no matching requirement"
            );
        }
    }
    snapshot.verify_files_unchanged()?;
    snapshot.verify_live_paths(directory, |_| false)?;
    Ok(snapshot)
}

impl ExistingOutput {
    fn snapshot(&self) -> &GraphArtifactSnapshot {
        match self {
            Self::Graph(graph) => graph.artifact_snapshot(),
            Self::Model(snapshot) => snapshot,
        }
    }
}

pub(super) fn verify_relocated_output(existing: &ExistingOutput, relocated: &Path) -> Result<()> {
    let snapshot = existing.snapshot();
    snapshot
        .verify_files_unchanged()
        .context("previous CompuTwin graph changed while being relocated")?;
    snapshot
        .verify_live_paths(relocated, |_| false)
        .context("relocated target does not match the previously opened CompuTwin graph")?;
    Ok(())
}

pub(super) fn remove_verified_relocated_output(
    existing: &ExistingOutput,
    relocated: &Path,
) -> Result<()> {
    remove_verified_relocated_graph(existing.snapshot(), relocated)
}

pub(super) fn rollback_or_preserve_quarantined_target(
    quarantine_root: &Path,
    quarantined_target: &Path,
    output: &Path,
    cause: anyhow::Error,
) -> anyhow::Error {
    let rollback = publish_staged_graph_no_replace(quarantined_target, output);
    match rollback {
        Ok(()) => match std::fs::remove_dir(quarantine_root) {
            Ok(()) => cause.context(format!(
                "previous graph target was restored to '{}' after publication failure",
                output.display()
            )),
            Err(cleanup_error) => anyhow::anyhow!(
                "{cause:#}; previous graph target was restored to '{}' after publication failure; non-empty quarantine was preserved at '{}': {cleanup_error}",
                output.display(),
                quarantine_root.display()
            ),
        },
        Err(rollback_error) => {
            anyhow::anyhow!(
                "{cause:#}; rollback failed: {rollback_error}; relocated target was preserved at '{}'",
                quarantined_target.display()
            )
        }
    }
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GraphCleanupFileIdentity {
    device: u64,
    inode: u64,
    length: u64,
    links: u64,
    modified_seconds: i64,
    modified_nanoseconds: i64,
    changed_seconds: i64,
    changed_nanoseconds: i64,
}

#[cfg(unix)]
impl GraphCleanupFileIdentity {
    fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt as _;

        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            length: metadata.len(),
            links: metadata.nlink(),
            modified_seconds: metadata.mtime(),
            modified_nanoseconds: metadata.mtime_nsec(),
            changed_seconds: metadata.ctime(),
            changed_nanoseconds: metadata.ctime_nsec(),
        }
    }

    fn same_object(self, other: Self) -> bool {
        self.device == other.device && self.inode == other.inode
    }
}

#[cfg(unix)]
#[derive(Debug)]
struct AnchoredGraphCleanupDirectory {
    handle: std::fs::File,
    relative_path: PathBuf,
    entries: Vec<AnchoredGraphCleanupEntry>,
}

#[cfg(unix)]
#[derive(Debug)]
enum AnchoredGraphCleanupEntry {
    File {
        name: std::ffi::CString,
        relative_path: PathBuf,
    },
    Directory {
        name: std::ffi::CString,
        directory: AnchoredGraphCleanupDirectory,
    },
}

#[cfg(unix)]
fn graph_cleanup_io(error: rustix::io::Errno) -> std::io::Error {
    std::io::Error::from_raw_os_error(error.raw_os_error())
}

#[cfg(unix)]
fn open_graph_cleanup_directory(
    parent: &std::fs::File,
    name: &std::ffi::CStr,
    path: &Path,
) -> Result<std::fs::File> {
    use rustix::fs::{openat, Mode, OFlags};

    openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map(std::fs::File::from)
    .map_err(graph_cleanup_io)
    .with_context(|| {
        format!(
            "Failed to anchor previous graph directory '{}'",
            path.display()
        )
    })
}

#[cfg(unix)]
fn retained_graph_entry<'a>(
    graph: &'a GraphArtifactSnapshot,
    relative_path: &Path,
) -> Result<&'a fabric_graph::GraphArtifactSnapshotEntry> {
    graph
        .entries()
        .binary_search_by(|entry| entry.relative_path().cmp(relative_path))
        .ok()
        .map(|index| &graph.entries()[index])
        .with_context(|| {
            format!(
                "previous graph cleanup found unowned entry '{}'",
                relative_path.display()
            )
        })
}

#[cfg(unix)]
fn verify_graph_cleanup_file(
    expected: &fabric_graph::GraphArtifactFile,
    current: &std::fs::File,
    relative_path: &Path,
) -> Result<()> {
    let retained_identity = expected
        .with_reader(|retained| {
            retained
                .metadata()
                .map(|metadata| GraphCleanupFileIdentity::from_metadata(&metadata))
        })
        .with_context(|| {
            format!(
                "previous graph retained file '{}' changed before cleanup",
                relative_path.display()
            )
        })?;
    let current_identity =
        GraphCleanupFileIdentity::from_metadata(&current.metadata().with_context(|| {
            format!(
                "Failed to inspect anchored previous graph file '{}'",
                relative_path.display()
            )
        })?);
    anyhow::ensure!(
        current_identity == retained_identity,
        "previous graph file '{}' no longer names the retained verified artifact",
        relative_path.display()
    );
    Ok(())
}

#[cfg(unix)]
fn anchor_graph_cleanup_directory(
    graph: &GraphArtifactSnapshot,
    handle: std::fs::File,
    relative_path: PathBuf,
    seen: &mut BTreeSet<PathBuf>,
) -> Result<AnchoredGraphCleanupDirectory> {
    use std::os::unix::ffi::OsStrExt as _;

    use rustix::fs::{openat, statat, AtFlags, Dir, FileType, Mode, OFlags};

    let before = GraphCleanupFileIdentity::from_metadata(
        &handle
            .metadata()
            .context("Failed to inspect anchored previous graph directory")?,
    );
    let mut directory = Dir::read_from(&handle)
        .map_err(graph_cleanup_io)
        .context("Failed to enumerate anchored previous graph directory")?;
    let mut entries = Vec::new();
    while let Some(entry) = directory.read() {
        let entry = entry
            .map_err(graph_cleanup_io)
            .context("Failed to enumerate anchored previous graph directory")?;
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        let name = std::ffi::CString::new(name.to_bytes())
            .context("previous graph entry name unexpectedly contains a NUL byte")?;
        let child_relative = relative_path.join(std::ffi::OsStr::from_bytes(name.as_bytes()));
        let expected = retained_graph_entry(graph, &child_relative)?;
        let metadata = statat(&handle, name.as_c_str(), AtFlags::SYMLINK_NOFOLLOW)
            .map_err(graph_cleanup_io)
            .with_context(|| {
                format!(
                    "Failed to inspect previous graph entry '{}'",
                    child_relative.display()
                )
            })?;
        let file_type = FileType::from_raw_mode(metadata.st_mode);
        match expected {
            fabric_graph::GraphArtifactSnapshotEntry::File(expected_file)
                if file_type.is_file() =>
            {
                let current = openat(
                    &handle,
                    name.as_c_str(),
                    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                    Mode::empty(),
                )
                .map(std::fs::File::from)
                .map_err(graph_cleanup_io)
                .with_context(|| {
                    format!(
                        "Failed to anchor previous graph file '{}'",
                        child_relative.display()
                    )
                })?;
                verify_graph_cleanup_file(expected_file, &current, &child_relative)?;
                entries.push(AnchoredGraphCleanupEntry::File {
                    name,
                    relative_path: child_relative.clone(),
                });
            }
            fabric_graph::GraphArtifactSnapshotEntry::Directory { .. } if file_type.is_dir() => {
                let child =
                    open_graph_cleanup_directory(&handle, name.as_c_str(), &child_relative)?;
                let directory =
                    anchor_graph_cleanup_directory(graph, child, child_relative.clone(), seen)?;
                entries.push(AnchoredGraphCleanupEntry::Directory { name, directory });
            }
            _ => {
                anyhow::bail!(
                    "previous graph entry '{}' changed kind before cleanup",
                    child_relative.display()
                );
            }
        }
        anyhow::ensure!(
            seen.insert(child_relative.clone()),
            "previous graph cleanup encountered duplicate entry '{}'",
            child_relative.display()
        );
    }
    let after = GraphCleanupFileIdentity::from_metadata(
        &handle
            .metadata()
            .context("Failed to recheck anchored previous graph directory")?,
    );
    anyhow::ensure!(
        before == after,
        "previous graph directory '{}' changed while cleanup was anchored",
        relative_path.display()
    );
    entries.sort_by(|left, right| {
        let left_path = match left {
            AnchoredGraphCleanupEntry::File { relative_path, .. } => relative_path,
            AnchoredGraphCleanupEntry::Directory { directory, .. } => &directory.relative_path,
        };
        let right_path = match right {
            AnchoredGraphCleanupEntry::File { relative_path, .. } => relative_path,
            AnchoredGraphCleanupEntry::Directory { directory, .. } => &directory.relative_path,
        };
        left_path.cmp(right_path)
    });
    Ok(AnchoredGraphCleanupDirectory {
        handle,
        relative_path,
        entries,
    })
}

#[cfg(unix)]
fn remove_anchored_graph_directory(
    graph: &GraphArtifactSnapshot,
    directory: &AnchoredGraphCleanupDirectory,
) -> Result<()> {
    use rustix::fs::{openat, unlinkat, AtFlags, Mode, OFlags};

    for entry in &directory.entries {
        match entry {
            AnchoredGraphCleanupEntry::File {
                name,
                relative_path,
            } => {
                let current = openat(
                    &directory.handle,
                    name.as_c_str(),
                    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                    Mode::empty(),
                )
                .map(std::fs::File::from)
                .map_err(graph_cleanup_io)
                .with_context(|| {
                    format!(
                        "Failed to re-open previous graph file '{}' before cleanup",
                        relative_path.display()
                    )
                })?;
                let expected = retained_graph_entry(graph, relative_path)?
                    .file()
                    .context("previous graph cleanup expected a retained regular file")?;
                verify_graph_cleanup_file(expected, &current, relative_path)?;
                unlinkat(&directory.handle, name.as_c_str(), AtFlags::empty())
                    .map_err(graph_cleanup_io)
                    .with_context(|| {
                        format!(
                            "Failed to remove anchored previous graph file '{}'",
                            relative_path.display()
                        )
                    })?;
            }
            AnchoredGraphCleanupEntry::Directory {
                name,
                directory: child,
            } => {
                let live_child = open_graph_cleanup_directory(
                    &directory.handle,
                    name.as_c_str(),
                    &child.relative_path,
                )?;
                let expected_identity = GraphCleanupFileIdentity::from_metadata(
                    &child
                        .handle
                        .metadata()
                        .context("Failed to inspect retained previous graph directory")?,
                );
                let live_identity = GraphCleanupFileIdentity::from_metadata(
                    &live_child
                        .metadata()
                        .context("Failed to inspect live previous graph directory")?,
                );
                anyhow::ensure!(
                    live_identity.same_object(expected_identity),
                    "previous graph directory '{}' was replaced before cleanup",
                    child.relative_path.display()
                );
                remove_anchored_graph_directory(graph, child)?;

                let live_child = open_graph_cleanup_directory(
                    &directory.handle,
                    name.as_c_str(),
                    &child.relative_path,
                )?;
                let live_identity = GraphCleanupFileIdentity::from_metadata(
                    &live_child
                        .metadata()
                        .context("Failed to recheck live previous graph directory")?,
                );
                anyhow::ensure!(
                    live_identity.same_object(expected_identity),
                    "previous graph directory '{}' was replaced during cleanup",
                    child.relative_path.display()
                );
                unlinkat(&directory.handle, name.as_c_str(), AtFlags::REMOVEDIR)
                    .map_err(graph_cleanup_io)
                    .with_context(|| {
                        format!(
                            "Failed to remove anchored previous graph directory '{}'",
                            child.relative_path.display()
                        )
                    })?;
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn remove_verified_relocated_graph_with_hook(
    graph: &GraphArtifactSnapshot,
    relocated: &Path,
    before_cleanup: impl FnOnce(),
) -> Result<()> {
    use std::os::unix::ffi::OsStrExt as _;

    use rustix::fs::{open, unlinkat, AtFlags, Mode, OFlags};

    graph
        .verify_files_unchanged()
        .context("previous CompuTwin graph changed before anchored cleanup")?;
    let parent_path = relocated.parent().unwrap_or_else(|| Path::new("."));
    let root_name = relocated
        .file_name()
        .context("previous graph cleanup target has no final path component")?;
    let root_name = std::ffi::CString::new(root_name.as_bytes())
        .context("previous graph cleanup target unexpectedly contains a NUL byte")?;
    let parent = open(
        parent_path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map(std::fs::File::from)
    .map_err(graph_cleanup_io)
    .with_context(|| {
        format!(
            "Failed to anchor previous graph parent '{}'",
            parent_path.display()
        )
    })?;
    let root = open_graph_cleanup_directory(&parent, root_name.as_c_str(), relocated)?;
    let mut seen = BTreeSet::new();
    let directory = anchor_graph_cleanup_directory(graph, root, PathBuf::new(), &mut seen)?;
    let expected = graph
        .entries()
        .iter()
        .map(|entry| entry.relative_path().to_path_buf())
        .collect::<BTreeSet<_>>();
    anyhow::ensure!(
        seen == expected,
        "previous graph inventory changed while cleanup was anchored"
    );

    before_cleanup();

    let root_identity = GraphCleanupFileIdentity::from_metadata(
        &directory
            .handle
            .metadata()
            .context("Failed to inspect retained previous graph root")?,
    );
    remove_anchored_graph_directory(graph, &directory)?;
    let live_root = open_graph_cleanup_directory(&parent, root_name.as_c_str(), relocated)?;
    let live_identity = GraphCleanupFileIdentity::from_metadata(
        &live_root
            .metadata()
            .context("Failed to inspect live previous graph root")?,
    );
    anyhow::ensure!(
        live_identity.same_object(root_identity),
        "previous graph root was replaced during cleanup"
    );
    unlinkat(&parent, root_name.as_c_str(), AtFlags::REMOVEDIR)
        .map_err(graph_cleanup_io)
        .with_context(|| {
            format!(
                "Failed to remove anchored previous graph directory '{}'",
                relocated.display()
            )
        })?;
    Ok(())
}

#[cfg(unix)]
fn remove_verified_relocated_graph(graph: &GraphArtifactSnapshot, relocated: &Path) -> Result<()> {
    remove_verified_relocated_graph_with_hook(graph, relocated, || {})
}

#[cfg(not(unix))]
fn remove_verified_relocated_graph(
    _graph: &GraphArtifactSnapshot,
    _relocated: &Path,
) -> Result<()> {
    anyhow::bail!("existing graph replacement requires Unix anchored filesystem operations")
}

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
pub(crate) fn publish_staged_graph_no_replace(staged_graph: &Path, output: &Path) -> Result<()> {
    use rustix::fs::{open, renameat_with, Mode, OFlags, RenameFlags};

    let source_parent_path = staged_graph.parent().unwrap_or_else(|| Path::new("."));
    let destination_parent_path = output.parent().unwrap_or_else(|| Path::new("."));
    let source_name = staged_graph
        .file_name()
        .context("staged graph path has no final component")?;
    let destination_name = output
        .file_name()
        .context("graph output path has no final component")?;
    let open_parent = |path: &Path| {
        // The caller may name an existing directory alias such as macOS /tmp,
        // or use a bare filename whose parent is the empty lexical path. Resolve
        // only the parent: resolving the final graph entry would bypass its
        // separate no-symlink preflight. Retain NOFOLLOW for the resolved parent
        // and descriptor-relative NOREPLACE publication below.
        let parent = if path.as_os_str().is_empty() {
            Path::new(".")
        } else {
            path
        };
        let resolved_parent = parent.canonicalize().with_context(|| {
            format!(
                "Failed to resolve graph publication parent '{}'",
                parent.display()
            )
        })?;
        open(
            &resolved_parent,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map(std::fs::File::from)
        .map_err(graph_cleanup_io)
        .with_context(|| {
            format!(
                "Failed to anchor graph publication parent '{}'",
                path.display()
            )
        })
    };
    let source_parent = open_parent(source_parent_path)?;
    let destination_parent = open_parent(destination_parent_path)?;
    renameat_with(
        &source_parent,
        source_name,
        &destination_parent,
        destination_name,
        RenameFlags::NOREPLACE,
    )
    .map_err(graph_cleanup_io)
    .with_context(|| {
        format!(
            "Failed to publish staged graph {} to {} without replacing an entry that appeared concurrently",
            staged_graph.display(),
            output.display()
        )
    })
}

#[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
pub(crate) fn publish_staged_graph_no_replace(_staged_graph: &Path, _output: &Path) -> Result<()> {
    anyhow::bail!(
        "graph publication requires an atomic no-replace filesystem primitive on this platform"
    )
}

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
fn ensure_atomic_graph_publication_supported() -> Result<()> {
    Ok(())
}

#[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
fn ensure_atomic_graph_publication_supported() -> Result<()> {
    anyhow::bail!(
        "existing graph replacement requires an atomic no-replace filesystem primitive on this platform"
    )
}

fn publish_verified_graph_replacement(
    staged_graph: &Path,
    output: &Path,
    existing_graph: ExistingOutput,
) -> Result<()> {
    ensure_atomic_graph_publication_supported()?;
    let parent = output.parent().unwrap_or_else(|| Path::new("."));
    let mut quarantine_builder = tempfile::Builder::new();
    quarantine_builder.prefix(".computwin-retired-graph-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        quarantine_builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let quarantine = quarantine_builder.tempdir_in(parent).with_context(|| {
        format!(
            "Failed to create graph replacement quarantine in {}",
            parent.display()
        )
    })?;
    // Disarm TempDir's recursive destructor before any user-accessible graph
    // is moved here. Every cleanup below is an explicit non-recursive remove.
    let quarantine_root = quarantine.keep();
    let quarantined_target = quarantine_root.join("previous.graph");
    if let Err(rename_error) = std::fs::rename(output, &quarantined_target) {
        let cause = anyhow::Error::from(rename_error).context(format!(
            "Failed to quarantine previous graph {} before replacement",
            output.display()
        ));
        return match std::fs::remove_dir(&quarantine_root) {
            Ok(()) => Err(cause),
            Err(cleanup_error) => Err(anyhow::anyhow!(
                "{cause:#}; quarantine data was preserved at '{}': {cleanup_error}",
                quarantine_root.display()
            )),
        };
    }

    if let Err(error) = verify_relocated_output(&existing_graph, &quarantined_target) {
        return Err(rollback_or_preserve_quarantined_target(
            &quarantine_root,
            &quarantined_target,
            output,
            error,
        ));
    }
    match std::fs::symlink_metadata(output) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => {
            return Err(rollback_or_preserve_quarantined_target(
                &quarantine_root,
                &quarantined_target,
                output,
                anyhow::anyhow!(
                    "graph output '{}' reappeared before staged publication",
                    output.display()
                ),
            ));
        }
        Err(error) => {
            return Err(rollback_or_preserve_quarantined_target(
                &quarantine_root,
                &quarantined_target,
                output,
                error.into(),
            ));
        }
    }
    if let Err(error) = publish_staged_graph_no_replace(staged_graph, output) {
        return Err(rollback_or_preserve_quarantined_target(
            &quarantine_root,
            &quarantined_target,
            output,
            error.into(),
        ));
    }

    // Cleanup is descriptor-relative and limited to the retained inventory.
    // The rename prevents ordinary path-based writers at the former public
    // target from reaching retired handles. POSIX has no atomic
    // identity-check-and-unlink operation, so cleanup assumes another same-UID
    // process does not deliberately mutate this random private 0700 namespace.
    // Unknown additions or swapped entries are otherwise preserved there.
    if let Err(error) = verify_relocated_output(&existing_graph, &quarantined_target) {
        anyhow::bail!(
            "{error:#}; published graph retained, and changed previous target was preserved at '{}'",
            quarantined_target.display()
        );
    }
    if let Err(error) = remove_verified_relocated_output(&existing_graph, &quarantined_target) {
        anyhow::bail!(
            "Failed to remove verified previous graph: {error}; published graph retained, and remaining previous graph data was preserved at '{}'",
            quarantined_target.display()
        );
    }
    std::fs::remove_dir(&quarantine_root).with_context(|| {
        format!(
            "Published graph retained, but non-empty graph quarantine was preserved at '{}'",
            quarantine_root.display()
        )
    })?;
    Ok(())
}

pub(crate) fn staged_graph_dir_for_output(output: &Path) -> Result<tempfile::TempDir> {
    let output = normalized_graph_output_path(output);
    drop(preflight_graph_output_replacement(&output)?);
    let parent = output.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create graph output parent {}", parent.display()))?;
    tempfile::Builder::new()
        .prefix(".computwin-build-")
        .tempdir_in(parent)
        .with_context(|| {
            format!(
                "Failed to create staged graph directory in {}",
                parent.display()
            )
        })
}

pub(crate) fn publish_graph_directory(staged_graph: &Path, output: &Path) -> Result<()> {
    let output = normalized_graph_output_path(output);
    // Repeat immediately before replacement so a final-component symlink or
    // unowned inventory introduced after staging cannot be replaced.
    if let Some(existing_graph) = preflight_graph_output_replacement(&output)? {
        return publish_verified_graph_replacement(staged_graph, &output, existing_graph);
    }
    match std::fs::symlink_metadata(&output) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => anyhow::bail!(
            "graph output '{}' appeared after replacement preflight and will not be replaced",
            output.display()
        ),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Failed to recheck graph output {}", output.display()));
        }
    }
    publish_staged_graph_no_replace(staged_graph, &output)?;
    Ok(())
}

#[cfg(all(test, unix))]
mod graph_publication_replacement_tests {
    use super::*;

    fn fixture_graph() -> (tempfile::TempDir, FabricGraph) {
        use fabric_graph::EdgeSink;
        let root = tempfile::tempdir().expect("create graph publication fixture dir");
        let out = root.path().join("fixture.graph");
        let mut builder = GraphBuilder::new(
            &out,
            TopologyMetadata {
                name: "fixture".into(),
                num_vertices: 0,
                estimated_edges: 0,
            },
        )
        .expect("create graph publication fixture");
        builder
            .set_typed_identity(
                vec![fabric_graph::HierarchyNodeSpec::new(
                    fabric_graph::HierarchyNodeId::from_stable_name("root"),
                    None,
                    fabric_graph::HierarchyKind::Datacenter,
                    0,
                    0,
                    "root",
                )],
                fabric_graph::ReachabilityScopeContract::Global,
            )
            .expect("set typed identity for graph publication fixture");
        builder
            .vertices_complete()
            .expect("complete vertices for graph publication fixture");
        builder.finish().expect("finish graph publication fixture");
        let graph = FabricGraph::open(&out).expect("open graph publication fixture");
        (root, graph)
    }

    #[test]
    fn swap_after_preflight_is_quarantined_verified_and_restored_without_deletion() {
        let (existing_root, existing_graph) = fixture_graph();
        let output = existing_graph.artifact_dir().to_path_buf();
        let detached_graph = existing_root.path().join("detached-original.graph");
        std::fs::rename(&output, &detached_graph).expect("swap out preflighted graph");
        let sentinel = output.join("operator-owned/keep.txt");
        std::fs::create_dir_all(sentinel.parent().expect("sentinel parent"))
            .expect("install unowned swap target");
        std::fs::write(&sentinel, b"do not delete\n").expect("write unowned swap sentinel");
        let (_staged_root, staged_graph) = fixture_graph();
        let staged_path = staged_graph.artifact_dir().to_path_buf();

        let error = publish_verified_graph_replacement(
            &staged_path,
            &output,
            ExistingOutput::Graph(existing_graph),
        )
        .expect_err("a post-preflight target swap must fail closed");

        assert!(
            error
                .to_string()
                .contains("previous graph target was restored"),
            "{error:#}"
        );
        assert_eq!(
            std::fs::read(&sentinel).expect("read restored unowned target"),
            b"do not delete\n",
            "the swapped-in unowned target must never be recursively deleted"
        );
        assert!(
            detached_graph.join("meta.json").is_file(),
            "the originally preflighted graph must remain detached and intact"
        );
        assert!(
            staged_path.join("meta.json").is_file(),
            "failed replacement must preserve the staged graph"
        );
    }

    #[test]
    fn rollback_failure_keeps_quarantined_target_at_reported_recovery_path() {
        let root = tempfile::tempdir().expect("create rollback containment root");
        let quarantine = tempfile::Builder::new()
            .prefix(".computwin-retired-graph-")
            .tempdir_in(root.path())
            .expect("create rollback quarantine");
        let quarantine_root = quarantine.keep();
        let quarantined_target = quarantine_root.join("previous.graph");
        let sentinel = quarantined_target.join("operator-owned/keep.txt");
        std::fs::create_dir_all(sentinel.parent().expect("sentinel parent"))
            .expect("create quarantined target");
        std::fs::write(&sentinel, b"do not delete\n").expect("write quarantine sentinel");
        let output = root.path().join("out.graph");
        std::fs::create_dir(&output).expect("make rollback destination unavailable");

        let error = rollback_or_preserve_quarantined_target(
            &quarantine_root,
            &quarantined_target,
            &output,
            anyhow::anyhow!("forced publication failure"),
        );

        assert!(error
            .to_string()
            .contains("relocated target was preserved at"));
        let retained_sentinels = std::fs::read_dir(root.path())
            .expect("read rollback containment root")
            .filter_map(Result::ok)
            .map(|entry| entry.path().join("previous.graph/operator-owned/keep.txt"))
            .filter(|path| path.is_file())
            .collect::<Vec<_>>();
        assert_eq!(
            retained_sentinels.len(),
            1,
            "rollback failure must retain exactly one recovery copy"
        );
        assert_eq!(
            std::fs::read(&retained_sentinels[0]).expect("read retained recovery sentinel"),
            b"do not delete\n"
        );
    }

    #[test]
    fn final_cleanup_boundary_preserves_new_unknown_entry() {
        let (_root, graph) = fixture_graph();
        let target = graph.artifact_dir().to_path_buf();
        let sentinel = target.join("operator-owned.keep");

        let error =
            remove_verified_relocated_graph_with_hook(graph.artifact_snapshot(), &target, || {
                std::fs::write(&sentinel, b"do not delete\n")
                    .expect("inject final-boundary unknown entry");
            })
            .expect_err("a final-boundary unknown entry must prevent directory removal");

        assert!(
            error
                .to_string()
                .contains("Failed to remove anchored previous graph directory"),
            "{error:#}"
        );
        assert_eq!(
            std::fs::read(&sentinel).expect("read preserved final-boundary entry"),
            b"do not delete\n"
        );
    }

    #[test]
    fn atomic_no_replace_preserves_concurrent_empty_destination() {
        let root = tempfile::tempdir().expect("create no-replace fixture");
        let staged = root.path().join("staged.graph");
        let output = root.path().join("output.graph");
        std::fs::create_dir(&staged).expect("create staged graph");
        std::fs::write(staged.join("staged.keep"), b"staged\n").expect("write staged sentinel");
        std::fs::create_dir(&output).expect("inject concurrent empty destination");

        publish_staged_graph_no_replace(&staged, &output)
            .expect_err("atomic publication must not replace a concurrent empty directory");

        assert!(
            output.is_dir(),
            "the concurrent destination directory must remain"
        );
        assert!(
            staged.join("staged.keep").is_file(),
            "failed no-replace publication must preserve the staged graph"
        );
    }

    #[test]
    fn verified_replacement_does_not_use_path_recursive_cleanup() {
        let source = include_str!("graph_output.rs");
        let start = source
            .find("fn publish_verified_graph_replacement")
            .expect("verified replacement source");
        let end = source[start..]
            .find("\npub(crate) fn staged_graph_dir_for_output")
            .map(|offset| start + offset)
            .expect("verified replacement boundary");
        let replacement = &source[start..end];

        assert!(
            !replacement.contains("remove_dir_all"),
            "verified graph replacement must use anchored exact-inventory cleanup"
        );
        let capability_check = replacement
            .find("ensure_atomic_graph_publication_supported()?")
            .expect("atomic publication capability preflight");
        let quarantine_create = replacement
            .find(".tempdir_in(parent)")
            .expect("quarantine creation");
        assert!(
            capability_check < quarantine_create,
            "unsupported platforms must fail before moving the public graph"
        );
        let keep = replacement
            .find("let quarantine_root = quarantine.keep()")
            .expect("recursive TempDir cleanup must be disarmed");
        let first_graph_move = replacement
            .find("std::fs::rename(output, &quarantined_target)")
            .expect("graph quarantine move");
        assert!(
            keep < first_graph_move,
            "TempDir recursive cleanup must be disarmed before moving the prior graph"
        );
        assert!(
            replacement.contains("Permissions::from_mode(0o700)"),
            "the retired graph namespace must be private before the prior graph is moved"
        );
        assert!(
            replacement.contains("std::fs::remove_dir(&quarantine_root)"),
            "the outer quarantine must only be removed non-recursively"
        );
    }

    #[test]
    fn staged_graph_publication_uses_atomic_no_replace() {
        let source = include_str!("graph_output.rs");
        let production_end = source
            .find("#[cfg(all(test, unix))]\nmod graph_publication_replacement_tests")
            .expect("graph publication test module boundary");
        let production = &source[..production_end];
        let helper_start = source
            .find("fn publish_staged_graph_no_replace")
            .expect("atomic no-replace graph publisher");
        let helper_end = source[helper_start..]
            .find("\nfn publish_verified_graph_replacement")
            .map(|offset| helper_start + offset)
            .expect("atomic publisher source boundary");
        let helper = &source[helper_start..helper_end];

        assert!(
            helper.contains("RenameFlags::NOREPLACE"),
            "supported platforms must publish graph directories atomically without replacement"
        );
        assert_eq!(
            production
                .matches("publish_staged_graph_no_replace(")
                .count(),
            5,
            "fresh, replacement, and rollback publication must use the no-replace helper"
        );
    }
}
