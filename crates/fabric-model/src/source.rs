//! Injectable file and directory access for native document loaders.

use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

/// File kind after resolving a directory entry's symlink, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// Regular file.
    File,
    /// Directory.
    Directory,
    /// Neither a regular file nor a directory, or an unresolved link.
    Other,
}

/// One immediate child; `name` must be a single ordinary path component.
#[derive(Clone, Debug)]
pub struct SourceEntry {
    /// Child name without a parent path.
    pub name: OsString,
    /// Kind used by native catalog traversal.
    pub kind: SourceKind,
}

/// A directory read, including its resolved identity for cycle detection.
#[derive(Clone, Debug)]
pub struct SourceDirectory {
    /// Canonical identity, independent of the spelling used to reach it.
    pub identity: PathBuf,
    /// Immediate children. Consumers determine traversal and precedence order.
    pub entries: Vec<SourceEntry>,
}

/// Loader I/O boundary. A capturing implementation supplies immutable bytes and
/// memberships; the ordinary CLI implementation reads the current filesystem.
pub trait SourceReader {
    /// Reader-specific failure, preserved by callers rather than stringified.
    type Error: std::error::Error + Send + Sync + 'static;

    /// Inspect a declared reference. Capturing implementations must retain the
    /// evidence used for this choice, including file contents or membership.
    fn read_kind(&mut self, path: &Path) -> Result<SourceKind, Self::Error>;

    /// Read a regular file's exact bytes.
    fn read_file(&mut self, path: &Path) -> Result<Arc<[u8]>, Self::Error>;

    /// Read all immediate children and their resolved traversal kinds.
    fn read_directory(&mut self, path: &Path) -> Result<SourceDirectory, Self::Error>;
}

/// Ordinary ambient filesystem behavior used by existing CLI callers.
pub struct FileSystemReader;

impl SourceReader for FileSystemReader {
    type Error = io::Error;

    fn read_kind(&mut self, path: &Path) -> io::Result<SourceKind> {
        let metadata = std::fs::metadata(path)?;
        Ok(if metadata.is_dir() {
            SourceKind::Directory
        } else if metadata.is_file() {
            SourceKind::File
        } else {
            SourceKind::Other
        })
    }

    fn read_file(&mut self, path: &Path) -> io::Result<Arc<[u8]>> {
        std::fs::read(path).map(Arc::from)
    }

    fn read_directory(&mut self, path: &Path) -> io::Result<SourceDirectory> {
        let identity = std::fs::canonicalize(path)?;
        let entries = std::fs::read_dir(path)?
            .map(|entry| {
                let entry = entry?;
                let path = entry.path();
                // Preserve the existing catalog's handling of broken links and
                // non-file entries. Capturing readers may reject untrackable input.
                let kind = if path.is_dir() {
                    SourceKind::Directory
                } else if path.is_file() {
                    SourceKind::File
                } else {
                    SourceKind::Other
                };
                Ok(SourceEntry {
                    name: entry.file_name(),
                    kind,
                })
            })
            .collect::<io::Result<_>>()?;
        Ok(SourceDirectory { identity, entries })
    }
}
