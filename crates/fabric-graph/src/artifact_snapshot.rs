//! Stable file-handle snapshot for one opened GraphIR artifact.
//!
//! Graph readers and trust digesting consume the same retained file handles.
//! A later rename or atomic replacement of an artifact path therefore cannot
//! make semantic graph reads refer to one inode while a receipt hashes another.

use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use sha2::{Digest, Sha256};

const DIGEST_BUFFER_BYTES: usize = 64 * 1024;

/// Largest file hashed at open when it is racy; a bigger racy file makes the open wait out the
/// stamp granularity instead (a SHA-256 of 16 MiB takes about as long as the 20 ms floor below,
/// so no racy file costs more than that wait, and a multi-GB file costs no hash at all).
const RACY_HASH_LIMIT_BYTES: u64 = 16 * 1024 * 1024;
/// Floor of the stamp granularity `G` on a file system with sub-second stamps.
const FINE_STAMP_FLOOR: Duration = Duration::from_millis(20);
/// `G` when a file's stamps are whole seconds (ext3, HFS+, FAT, some NFS): the ctime nanoseconds
/// and the mtime nanoseconds are both zero, which a fine stamp has with probability 1e-18. A
/// write in the same second carries the same stamp, so `G` must exceed one second; it is two.
const WHOLE_SECOND_STAMP_GRANULARITY: Duration = Duration::from_secs(2);
/// Longest wait an open accepts for a large racy file; a stamp further in the future than this
/// (a clock set back, a file copied with its stamps) is hashed instead of waited for.
const RACY_WAIT_LIMIT: Duration = Duration::from_secs(2);
/// Stamp moves an open follows while it waits for a large file before it gives up.
const RACY_WAIT_ROUNDS: usize = 64;

type Clock = Arc<dyn Fn() -> SystemTime + Send + Sync>;

/// `G` for files with sub-second stamps.
///
/// Linux stamps a file with the coarse kernel clock, which advances once per tick (1 ms at
/// HZ=1000 to 10 ms at HZ=100; 4 ms was measured on the qualification pod, RT-ARCH-481). A write
/// that happens `tick` or more after a stamp `s` is stamped strictly later than `s`, so `G` only
/// has to be at least one tick; it is twice the tick the kernel reports through
/// `clock_getres(CLOCK_REALTIME_COARSE)`, floored at 20 ms (the fine clock we read for `now`
/// and the coarse one differ by up to a tick, and a virtualised host may report less than it
/// delivers). Elsewhere (APFS stamps in nanoseconds) the floor is used.
///
/// Not covered: a file system whose stamps come from another machine's clock (a network mount)
/// and lag ours by more than `G`; such a file looks old and keeps the hole.
fn fine_stamp_granularity() -> Duration {
    static GRANULARITY: OnceLock<Duration> = OnceLock::new();
    *GRANULARITY.get_or_init(|| {
        #[cfg(target_os = "linux")]
        {
            let mut tick = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: `tick` is a valid out-pointer for the duration of the call.
            if unsafe { libc::clock_getres(libc::CLOCK_REALTIME_COARSE, &mut tick) } == 0
                && tick.tv_sec >= 0
                && tick.tv_nsec >= 0
            {
                let tick = Duration::new(tick.tv_sec as u64, tick.tv_nsec as u32);
                return (tick * 2).max(FINE_STAMP_FLOOR);
            }
        }
        FINE_STAMP_FLOOR
    })
}

/// How one capture reads the clock and waits; tests inject both.
pub(crate) struct CaptureEnv {
    now: Clock,
    sleep: Box<dyn Fn(Duration) + Send + Sync>,
    fine_granularity: Duration,
    hash_limit: u64,
}

impl Default for CaptureEnv {
    fn default() -> Self {
        Self {
            now: Arc::new(SystemTime::now),
            sleep: Box::new(std::thread::sleep),
            fine_granularity: fine_stamp_granularity(),
            hash_limit: RACY_HASH_LIMIT_BYTES,
        }
    }
}

#[cfg(test)]
static SNAPSHOT_PROMOTION_HOOK: Mutex<
    Option<(std::thread::ThreadId, Box<dyn Fn() + Send + Sync>)>,
> = Mutex::new(None);

#[cfg(test)]
static SNAPSHOT_ENTRY_HOOK: Mutex<Option<Box<dyn Fn(&Path) + Send + Sync>>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Eq)]
struct CachedContentDigest {
    size: u64,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileIdentity {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(unix)]
    links: u64,
    #[cfg(unix)]
    ctime_seconds: i64,
    #[cfg(unix)]
    ctime_nanoseconds: i64,
}

impl FileIdentity {
    fn from_metadata(metadata: &Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
            #[cfg(unix)]
            links: metadata.nlink(),
            #[cfg(unix)]
            ctime_seconds: metadata.ctime(),
            #[cfg(unix)]
            ctime_nanoseconds: metadata.ctime_nsec(),
        }
    }
}

/// One regular file retained by an open [`crate::FabricGraph`].
pub struct GraphArtifactFile {
    relative_path: PathBuf,
    file: Mutex<File>,
    identity: FileIdentity,
    cached_digest: OnceLock<CachedContentDigest>,
    /// Racy-clean rule (RT-ARCH-971): a file whose stamps were not safely older than the moment
    /// it was opened cannot be vouched for by metadata, because a same-length rewrite inside the
    /// same clock tick leaves every compared field equal. Such a file is hashed at open and
    /// re-hashed at every check until the clock has passed its stamps by the granularity.
    racy: Option<RacyFile>,
}

struct RacyFile {
    /// Content of the file when it was opened.
    opened: CachedContentDigest,
    /// True until a check made after `settled_after` has matched `opened`.
    pending: AtomicBool,
    /// The newest stamp of the file plus the granularity: a write after this instant carries a
    /// strictly later change time than the one recorded in the identity.
    settled_after: SystemTime,
    clock: Clock,
}

impl std::fmt::Debug for GraphArtifactFile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GraphArtifactFile")
            .field("relative_path", &self.relative_path)
            .field("identity", &self.identity)
            .finish_non_exhaustive()
    }
}

impl GraphArtifactFile {
    /// Path relative to the GraphIR root, retained without UTF-8 coercion.
    pub fn relative_path(&self) -> &Path {
        &self.relative_path
    }

    /// A racy file's identity proves nothing, so the live path must hold the same bytes.
    fn same_opened_bytes(&self, live: &Self) -> bool {
        match &self.racy {
            Some(racy) if racy.pending.load(Ordering::Acquire) => {
                let live = live.file.lock();
                hash_through_handle(&live).is_ok_and(|bytes| bytes == racy.opened)
            }
            _ => true,
        }
    }

    fn verify_locked(&self, file: &File) -> io::Result<()> {
        let actual = FileIdentity::from_metadata(&file.metadata()?);
        if actual != self.identity {
            return Err(changed_artifact(&self.relative_path));
        }
        self.verify_racy(file)
    }

    /// For a file that was racy when opened, metadata equality proves nothing: compare its bytes
    /// with the ones hashed at open. The clock is read before the hash, so a write after a
    /// matching check that settled the file is a write after the tick and changes the identity.
    fn verify_racy(&self, file: &File) -> io::Result<()> {
        let Some(racy) = &self.racy else {
            return Ok(());
        };
        if !racy.pending.load(Ordering::Acquire) {
            return Ok(());
        }
        let now = (racy.clock)();
        let hashed = hash_through_handle(file)?;
        #[cfg(test)]
        if let Some((thread, hook)) = SNAPSHOT_PROMOTION_HOOK.lock().as_ref() {
            if *thread == std::thread::current().id() {
                hook();
            }
        }
        if hashed != racy.opened {
            return Err(changed_artifact(&self.relative_path));
        }
        if now >= racy.settled_after {
            racy.pending.store(false, Ordering::Release);
        }
        Ok(())
    }

    pub(crate) fn try_clone_file(&self) -> io::Result<File> {
        let file = self.file.lock();
        self.verify_locked(&file)?;
        file.try_clone()
    }

    /// Read this exact retained file handle from byte zero.
    ///
    /// The handle identity is checked both before and after the callback so a
    /// same-inode write during streaming fails closed.
    pub fn with_reader<T>(&self, read: impl FnOnce(&mut File) -> io::Result<T>) -> io::Result<T> {
        let mut file = self.file.lock();
        self.verify_locked(&file)?;
        file.seek(SeekFrom::Start(0))?;
        let result = read(&mut file)?;
        self.verify_locked(&file)?;
        Ok(result)
    }

    /// The retained bytes and their SHA-256 (`sha256:<hex>`), read once through the retained
    /// handle. The digest is cached exactly as [`Self::sha256_digest`] caches it, so a later
    /// graph digest or lowering validation does not read the file a second time (RT-ARCH-760).
    pub fn read_with_sha256(&self) -> io::Result<(Vec<u8>, String)> {
        let mut file = self.file.lock();
        self.verify_locked(&file)?;
        file.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::with_capacity(self.identity.len as usize);
        file.read_to_end(&mut bytes)?;
        self.verify_locked(&file)?;
        let computed = CachedContentDigest {
            size: bytes.len() as u64,
            sha256: format!("sha256:{:x}", Sha256::digest(&bytes)),
        };
        if let Some(cached) = self.cached_digest.get() {
            if cached != &computed {
                return Err(changed_artifact(&self.relative_path));
            }
        } else {
            self.cached_digest
                .set(computed.clone())
                .expect("digest cache is written while holding the file lock");
        }
        Ok((bytes, computed.sha256))
    }

    /// SHA-256 of the retained bytes, cached before any path detachment.
    ///
    /// A detached inode is accepted only when an earlier digest exists and a
    /// fresh read still matches it. This preserves exact atomic-replacement
    /// semantics without treating an `nlink == 0` transition as proof that a
    /// writable retained inode was not changed.
    pub fn sha256_digest(&self) -> io::Result<(u64, String)> {
        let mut file = self.file.lock();
        let before = FileIdentity::from_metadata(&file.metadata()?);
        let detached = self.identity.is_detached_version_of(&before);
        if before != self.identity && !detached {
            return Err(changed_artifact(&self.relative_path));
        }
        self.verify_racy(&file)?;
        if !detached {
            if let Some(cached) = self.cached_digest.get() {
                return Ok((cached.size, cached.sha256.clone()));
            }
        } else if self.cached_digest.get().is_none() {
            return Err(changed_artifact(&self.relative_path));
        }

        file.seek(SeekFrom::Start(0))?;
        let mut hasher = Sha256::new();
        let mut size = 0u64;
        let mut buffer = [0u8; DIGEST_BUFFER_BYTES];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            size = size.checked_add(read as u64).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "GraphIR artifact byte count exceeds u64",
                )
            })?;
            hasher.update(&buffer[..read]);
        }
        let after = FileIdentity::from_metadata(&file.metadata()?);
        if after != before {
            return Err(changed_artifact(&self.relative_path));
        }
        let sha256 = format!("sha256:{:x}", hasher.finalize());
        let computed = CachedContentDigest { size, sha256 };
        if let Some(cached) = self.cached_digest.get() {
            if cached != &computed {
                return Err(changed_artifact(&self.relative_path));
            }
            return Ok((cached.size, cached.sha256.clone()));
        }
        self.cached_digest
            .set(computed.clone())
            .expect("digest cache is written while holding the file lock");
        Ok((computed.size, computed.sha256))
    }
}

/// Bytes and SHA-256 of a whole file read by offset, so the handle's position is untouched.
#[cfg(unix)]
fn hash_through_handle(file: &File) -> io::Result<CachedContentDigest> {
    use std::os::unix::fs::FileExt;

    let mut hasher = Sha256::new();
    let mut size = 0u64;
    let mut buffer = [0u8; DIGEST_BUFFER_BYTES];
    loop {
        let read = file.read_at(&mut buffer, size)?;
        if read == 0 {
            break;
        }
        size += read as u64;
        hasher.update(&buffer[..read]);
    }
    Ok(CachedContentDigest {
        size,
        sha256: format!("sha256:{:x}", hasher.finalize()),
    })
}

/// Racy-clean decision for one file at open time `now` (see `GraphArtifactFile::racy`): the
/// instant after which a write is certain to change the change time, if `now` is not yet there.
///
/// Reads the file's ctime and mtime, the newest of the two plus `G` (whole-second stamps: 2 s;
/// otherwise `fine`). A stamp in the future makes `settled_after` future too, so the file is
/// racy until the clock gets there.
#[cfg(unix)]
fn racy_settled_after(
    identity: &FileIdentity,
    now: SystemTime,
    fine: Duration,
) -> Option<SystemTime> {
    let at = |seconds: i64, nanoseconds: i64| {
        let seconds = u64::try_from(seconds).unwrap_or(0);
        UNIX_EPOCH + Duration::new(seconds, u32::try_from(nanoseconds).unwrap_or(0))
    };
    let changed = at(identity.ctime_seconds, identity.ctime_nanoseconds);
    let modified = identity.modified.unwrap_or(changed);
    let whole_seconds = identity.ctime_nanoseconds == 0
        && modified
            .duration_since(UNIX_EPOCH)
            .is_ok_and(|since| since.subsec_nanos() == 0);
    let granularity = if whole_seconds {
        WHOLE_SECOND_STAMP_GRANULARITY
    } else {
        fine
    };
    let settled_after = changed.max(modified) + granularity;
    (now < settled_after).then_some(settled_after)
}

fn changed_artifact(relative_path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "GraphIR artifact '{}' changed after its stable snapshot was opened",
            relative_path.display()
        ),
    )
}

impl FileIdentity {
    fn is_detached_version_of(&self, actual: &Self) -> bool {
        #[cfg(unix)]
        {
            return self.len == actual.len
                && self.modified == actual.modified
                && self.device == actual.device
                && self.inode == actual.inode
                && self.links > 0
                && actual.links == 0;
        }
        #[cfg(not(unix))]
        {
            false
        }
    }
}

/// Entry kind captured without following special filesystem objects.
#[derive(Debug)]
pub enum GraphArtifactSnapshotEntry {
    File(GraphArtifactFile),
    Directory { relative_path: PathBuf },
    Unsupported { relative_path: PathBuf },
}

impl GraphArtifactSnapshotEntry {
    pub fn relative_path(&self) -> &Path {
        match self {
            Self::File(file) => file.relative_path(),
            Self::Directory { relative_path } => relative_path,
            Self::Unsupported { relative_path } => relative_path,
        }
    }

    pub fn file(&self) -> Option<&GraphArtifactFile> {
        match self {
            Self::File(file) => Some(file),
            Self::Directory { .. } | Self::Unsupported { .. } => None,
        }
    }

    pub fn is_directory(&self) -> bool {
        matches!(self, Self::Directory { .. })
    }
}

/// Exact regular-file handles present when one GraphIR was opened.
///
/// Retaining a handle prevents path retargeting but does not freeze an inode:
/// callers that cross a trust boundary must verify identities around semantic
/// reads because a same-inode write can alter an existing memory map.
#[derive(Debug)]
pub struct GraphArtifactSnapshot {
    entries: Vec<GraphArtifactSnapshotEntry>,
}

impl GraphArtifactSnapshot {
    /// Capture a directory inventory without following symbolic links.
    pub fn capture(root: &Path) -> io::Result<Self> {
        Self::capture_with(root, &CaptureEnv::default())
    }

    /// `capture` with an injected clock, sleep and bounds (tests).
    pub(crate) fn capture_with(root: &Path, env: &CaptureEnv) -> io::Result<Self> {
        #[cfg(not(unix))]
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "secure GraphIR snapshot traversal requires anchored no-follow directory handles",
        ));

        #[cfg(unix)]
        let root_directory = open_directory_no_follow(root)?;
        #[cfg(unix)]
        let root_before = FileIdentity::from_metadata(&root_directory.metadata()?);
        let mut entries = Vec::new();
        #[cfg(unix)]
        collect_entries_anchored(root, &root_directory, Path::new(""), &mut entries, env)?;
        #[cfg(unix)]
        if root_before != FileIdentity::from_metadata(&root_directory.metadata()?) {
            return Err(inventory_changed(root));
        }
        entries.sort_unstable_by(|left, right| left.relative_path().cmp(right.relative_path()));
        Ok(Self { entries })
    }

    /// Canonical relative-path order of every captured filesystem entry.
    pub fn entries(&self) -> &[GraphArtifactSnapshotEntry] {
        &self.entries
    }

    fn entry(&self, relative_path: &Path) -> Option<&GraphArtifactSnapshotEntry> {
        self.entries
            .binary_search_by(|entry| entry.relative_path().cmp(relative_path))
            .ok()
            .map(|index| &self.entries[index])
    }

    pub(crate) fn open_file(&self, relative_path: impl AsRef<Path>) -> io::Result<File> {
        let relative_path = relative_path.as_ref();
        let entry = self.entry(relative_path).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "GraphIR snapshot does not contain '{}'",
                    relative_path.display()
                ),
            )
        })?;
        let file = entry.file().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "GraphIR snapshot entry '{}' is not a regular file",
                    relative_path.display()
                ),
            )
        })?;
        file.try_clone_file()
    }

    pub(crate) fn contains_file(&self, relative_path: impl AsRef<Path>) -> bool {
        self.entry(relative_path.as_ref())
            .is_some_and(|entry| entry.file().is_some())
    }

    pub(crate) fn contains_directory(&self, relative_path: impl AsRef<Path>) -> bool {
        self.entry(relative_path.as_ref())
            .is_some_and(GraphArtifactSnapshotEntry::is_directory)
    }

    /// Verify the metadata of every retained regular file.
    pub fn verify_files_unchanged(&self) -> io::Result<()> {
        for entry in &self.entries {
            if let Some(file) = entry.file() {
                let retained = file.file.lock();
                file.verify_locked(&retained)?;
            }
        }
        Ok(())
    }

    /// Verify that live artifact paths still name the exact captured inventory.
    ///
    /// This is intentionally separate from retained-handle reads: an open
    /// graph remains a valid snapshot across atomic path replacement, while a
    /// publisher can use this check to refuse writing a receipt beside bytes
    /// that no longer name that snapshot.
    pub fn verify_live_paths(
        &self,
        root: &Path,
        excluded: impl Fn(&Path) -> bool,
    ) -> io::Result<()> {
        let current = Self::capture(root)?;
        let mut expected = self
            .entries
            .iter()
            .filter(|entry| !excluded(entry.relative_path()));
        let mut actual = current
            .entries
            .iter()
            .filter(|entry| !excluded(entry.relative_path()));
        loop {
            match (expected.next(), actual.next()) {
                (None, None) => return Ok(()),
                (Some(expected), Some(actual))
                    if expected.relative_path() == actual.relative_path() =>
                {
                    match (expected, actual) {
                        (
                            GraphArtifactSnapshotEntry::File(expected),
                            GraphArtifactSnapshotEntry::File(actual),
                        ) if expected.identity == actual.identity
                            && expected.same_opened_bytes(actual) => {}
                        (
                            GraphArtifactSnapshotEntry::Directory { .. },
                            GraphArtifactSnapshotEntry::Directory { .. },
                        ) => {}
                        _ => return Err(inventory_changed(root)),
                    }
                }
                _ => return Err(inventory_changed(root)),
            }
        }
    }
}

fn inventory_changed(root: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "GraphIR artifact inventory under '{}' no longer names the opened snapshot",
            root.display()
        ),
    )
}

#[cfg(unix)]
fn collect_entries_anchored(
    root: &Path,
    directory: &File,
    relative_directory: &Path,
    entries: &mut Vec<GraphArtifactSnapshotEntry>,
    env: &CaptureEnv,
) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;

    use rustix::fs::{openat, Dir, Mode, OFlags};

    let before = FileIdentity::from_metadata(&directory.metadata()?);
    let mut stream = Dir::read_from(directory).map_err(rustix_io)?;
    while let Some(entry) = stream.read() {
        let entry = entry.map_err(rustix_io)?;
        let name = entry.file_name();
        if name.to_bytes() == b"." || name.to_bytes() == b".." {
            continue;
        }
        let relative_path = relative_directory.join(std::ffi::OsStr::from_bytes(name.to_bytes()));
        let file_type = entry.file_type();
        #[cfg(test)]
        if let Some(hook) = SNAPSHOT_ENTRY_HOOK.lock().as_ref() {
            hook(&relative_path);
        }
        if file_type.is_dir() {
            let child = openat(
                directory,
                name,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(rustix_io)?;
            let child = File::from(child);
            let metadata = child.metadata()?;
            if !metadata.is_dir() || (entry.ino() != 0 && entry.ino() != metadata.ino()) {
                return Err(inventory_changed(root));
            }
            entries.push(GraphArtifactSnapshotEntry::Directory {
                relative_path: relative_path.clone(),
            });
            collect_entries_anchored(root, &child, &relative_path, entries, env)?;
        } else if file_type.is_file() {
            let child = openat(
                directory,
                name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(rustix_io)?;
            let file = File::from(child);
            let metadata = file.metadata()?;
            if !metadata.is_file() || (entry.ino() != 0 && entry.ino() != metadata.ino()) {
                return Err(inventory_changed(root));
            }
            let mut identity = FileIdentity::from_metadata(&metadata);
            let cached_digest = OnceLock::new();
            let mut rounds = 0;
            let racy = loop {
                let now = (env.now)();
                let Some(settled_after) = racy_settled_after(&identity, now, env.fine_granularity)
                else {
                    break None;
                };
                let wait = settled_after.duration_since(now).unwrap_or_default();
                if identity.len > env.hash_limit && wait <= RACY_WAIT_LIMIT {
                    // A big racy file is not hashed: the open waits until its stamps are safely
                    // old, looks again (a writer may have moved them) and then trusts metadata.
                    // Nothing has read the file yet, so its bytes after the wait are the ones
                    // the graph will use.
                    rounds += 1;
                    if rounds > RACY_WAIT_ROUNDS {
                        return Err(inventory_changed(root));
                    }
                    (env.sleep)(wait);
                    identity = FileIdentity::from_metadata(&file.metadata()?);
                    continue;
                }
                let opened = hash_through_handle(&file)?;
                if FileIdentity::from_metadata(&file.metadata()?) != identity {
                    return Err(inventory_changed(root));
                }
                cached_digest
                    .set(opened.clone())
                    .expect("digest cache is empty at capture");
                break Some(RacyFile {
                    opened,
                    pending: AtomicBool::new(true),
                    settled_after,
                    clock: Arc::clone(&env.now),
                });
            };
            entries.push(GraphArtifactSnapshotEntry::File(GraphArtifactFile {
                relative_path,
                file: Mutex::new(file),
                identity,
                cached_digest,
                racy,
            }));
        } else {
            entries.push(GraphArtifactSnapshotEntry::Unsupported { relative_path });
        }
    }
    if before != FileIdentity::from_metadata(&directory.metadata()?) {
        return Err(inventory_changed(root));
    }
    Ok(())
}

#[cfg(unix)]
fn open_directory_no_follow(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut options = OpenOptions::new();
    options.read(true);
    options.custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC);
    options.open(path)
}

#[cfg(unix)]
fn rustix_io(error: rustix::io::Errno) -> io::Error {
    io::Error::from_raw_os_error(error.raw_os_error())
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use super::*;

    #[test]
    fn directory_swapped_to_symlink_during_traversal_fails_closed() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("race")).unwrap();
        std::fs::write(root.path().join("race/inside.bin"), b"inside").unwrap();
        std::fs::write(external.path().join("escaped.bin"), b"escaped").unwrap();

        let swapped = Arc::new(AtomicBool::new(false));
        let swapped_by_hook = Arc::clone(&swapped);
        let root_path = root.path().to_path_buf();
        let external_path = external.path().to_path_buf();
        *SNAPSHOT_ENTRY_HOOK.lock() = Some(Box::new(move |relative| {
            if relative == Path::new("race") && !swapped_by_hook.swap(true, Ordering::SeqCst) {
                std::fs::rename(root_path.join("race"), root_path.join("detached")).unwrap();
                symlink(&external_path, root_path.join("race")).unwrap();
            }
        }));

        let result = GraphArtifactSnapshot::capture(root.path());
        *SNAPSHOT_ENTRY_HOOK.lock() = None;
        assert!(swapped.load(Ordering::SeqCst));
        assert!(
            result.is_err(),
            "a raced directory symlink must never be followed"
        );
    }

    /// The clock of one test: a pinned instant, or the real clock when none is pinned.
    #[derive(Clone, Default)]
    struct TestClock(Arc<Mutex<Option<SystemTime>>>);

    impl TestClock {
        fn pin(&self, at: Option<SystemTime>) {
            *self.0.lock() = at;
        }

        fn now(&self) -> SystemTime {
            let pinned = *self.0.lock();
            pinned.unwrap_or_else(SystemTime::now)
        }

        /// An environment whose sleeps move a pinned clock forward and are counted.
        fn env(&self, hash_limit: u64, sleeps: &Arc<Mutex<Vec<Duration>>>) -> CaptureEnv {
            let for_now = self.clone();
            let for_sleep = self.clone();
            let sleeps = Arc::clone(sleeps);
            CaptureEnv {
                now: Arc::new(move || for_now.now()),
                sleep: Box::new(move |wait| {
                    sleeps.lock().push(wait);
                    let pinned = *for_sleep.0.lock();
                    if let Some(at) = pinned {
                        for_sleep.pin(Some(at + wait));
                    }
                }),
                fine_granularity: FINE_STAMP_FLOOR,
                hash_limit,
            }
        }
    }

    /// Make the handle's recorded identity equal the live one, as a same-length rewrite inside
    /// one coarse clock tick does on a file system whose stamps advance every few milliseconds
    /// (RT-ARCH-971). The change time cannot be pinned through any API, so the test adopts the
    /// post-rewrite metadata as the recorded identity instead.
    fn adopt_current_identity(snapshot: &mut GraphArtifactSnapshot, name: &str) {
        for entry in &mut snapshot.entries {
            if let GraphArtifactSnapshotEntry::File(file) = entry {
                if file.relative_path == Path::new(name) {
                    let live = file.file.lock().metadata().unwrap();
                    file.identity = FileIdentity::from_metadata(&live);
                }
            }
        }
    }

    fn file_of<'a>(snapshot: &'a GraphArtifactSnapshot, name: &str) -> &'a GraphArtifactFile {
        snapshot
            .entries()
            .iter()
            .find_map(|entry| {
                entry
                    .file()
                    .filter(|f| f.relative_path() == Path::new(name))
            })
            .unwrap()
    }

    fn stamp_of(path: &Path) -> SystemTime {
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::metadata(path).unwrap();
        let ctime =
            UNIX_EPOCH + Duration::new(metadata.ctime() as u64, metadata.ctime_nsec() as u32);
        ctime.max(metadata.modified().unwrap())
    }

    fn fresh_file(content: &[u8]) -> (tempfile::TempDir, PathBuf, SystemTime) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("evidence.bin");
        std::fs::write(&path, content).unwrap();
        let stamp = stamp_of(&path);
        (root, path, stamp)
    }

    fn no_sleeps() -> Arc<Mutex<Vec<Duration>>> {
        Arc::new(Mutex::new(Vec::new()))
    }

    #[test]
    fn same_tick_rewrite_of_a_fresh_file_is_never_vouched_for() {
        for (name, read) in [("digest", 0), ("reader", 1), ("bytes", 2)] {
            let (root, path, stamp) = fresh_file(b"one");
            let clock = TestClock::default();
            clock.pin(Some(stamp));
            let env = clock.env(RACY_HASH_LIMIT_BYTES, &no_sleeps());
            let mut snapshot = GraphArtifactSnapshot::capture_with(root.path(), &env).unwrap();
            let file = file_of(&snapshot, "evidence.bin");
            assert!(file.racy.is_some(), "{name}: opened in its own tick: racy");
            assert_eq!(file.cached_digest.get().unwrap().size, 3, "hashed at open");
            assert_eq!(file.sha256_digest().unwrap().0, 3);
            std::fs::write(&path, b"two").unwrap();
            adopt_current_identity(&mut snapshot, "evidence.bin");
            let file = file_of(&snapshot, "evidence.bin");
            let verdict = match read {
                0 => file.sha256_digest().map(|_| ()),
                1 => file.with_reader(|_| Ok(())),
                _ => file.read_with_sha256().map(|_| ()),
            };
            assert!(verdict.is_err(), "{name}: changed bytes were vouched for");
        }
    }

    #[test]
    fn a_racy_file_is_promoted_only_after_the_clock_passed_and_the_hash_matched() {
        let (root, path, stamp) = fresh_file(b"one");
        let clock = TestClock::default();
        clock.pin(Some(stamp));
        let env = clock.env(RACY_HASH_LIMIT_BYTES, &no_sleeps());
        let mut snapshot = GraphArtifactSnapshot::capture_with(root.path(), &env).unwrap();
        let file = file_of(&snapshot, "evidence.bin");
        let racy = file.racy.as_ref().unwrap();
        // Clock inside the window: a matching check keeps it pending.
        file.sha256_digest().unwrap();
        assert!(racy.pending.load(Ordering::Acquire));
        // Clock past the window: a matching check promotes it.
        clock.pin(Some(racy.settled_after));
        file.with_reader(|_| Ok(())).unwrap();
        assert!(!racy.pending.load(Ordering::Acquire));
        // Promoted: metadata alone decides. A write whose change time differs is refused.
        std::fs::write(&path, b"two").unwrap();
        for entry in &mut snapshot.entries {
            if let GraphArtifactSnapshotEntry::File(file) = entry {
                file.identity.ctime_seconds -= 1;
            }
        }
        assert!(file_of(&snapshot, "evidence.bin").sha256_digest().is_err());
    }

    #[test]
    fn a_failed_hash_never_promotes() {
        let (root, path, stamp) = fresh_file(b"one");
        let clock = TestClock::default();
        clock.pin(Some(stamp));
        let env = clock.env(RACY_HASH_LIMIT_BYTES, &no_sleeps());
        let mut snapshot = GraphArtifactSnapshot::capture_with(root.path(), &env).unwrap();
        std::fs::write(&path, b"two").unwrap();
        adopt_current_identity(&mut snapshot, "evidence.bin");
        let file = file_of(&snapshot, "evidence.bin");
        let racy = file.racy.as_ref().unwrap();
        clock.pin(Some(racy.settled_after));
        assert!(file.sha256_digest().is_err());
        assert!(racy.pending.load(Ordering::Acquire));
    }

    /// The promotion step reads the clock, then hashes, then clears the flag. A write that lands
    /// between the hash and the flag happens after the clock read, hence after `settled_after`,
    /// so it carries a later change time and the next metadata check refuses it.
    #[test]
    fn a_write_between_the_rehash_and_the_promotion_is_refused_afterwards() {
        let (root, path, stamp) = fresh_file(b"one");
        let clock = TestClock::default();
        clock.pin(Some(stamp));
        let env = clock.env(RACY_HASH_LIMIT_BYTES, &no_sleeps());
        let snapshot = GraphArtifactSnapshot::capture_with(root.path(), &env).unwrap();
        let file = file_of(&snapshot, "evidence.bin");
        let racy = file.racy.as_ref().unwrap();
        // The real clock from here on, past the window by its own reading.
        clock.pin(None);
        while SystemTime::now() < racy.settled_after {
            std::thread::yield_now();
        }
        *SNAPSHOT_PROMOTION_HOOK.lock() = Some((
            std::thread::current().id(),
            Box::new(move || {
                std::fs::write(&path, b"two").unwrap();
            }),
        ));
        let first = file.sha256_digest();
        *SNAPSHOT_PROMOTION_HOOK.lock() = None;
        assert!(first.is_ok(), "the hash was taken before the write");
        assert!(!racy.pending.load(Ordering::Acquire), "promoted");
        assert!(
            file.sha256_digest().is_err(),
            "the later write is refused by metadata"
        );
    }

    #[test]
    fn a_large_racy_file_waits_out_the_granularity_instead_of_hashing() {
        let (root, _path, stamp) = fresh_file(&[7u8; 100]);
        let clock = TestClock::default();
        clock.pin(Some(stamp));
        let sleeps = no_sleeps();
        let env = clock.env(10, &sleeps);
        let snapshot = GraphArtifactSnapshot::capture_with(root.path(), &env).unwrap();
        let file = file_of(&snapshot, "evidence.bin");
        assert!(file.racy.is_none(), "after the wait metadata is sound");
        assert!(file.cached_digest.get().is_none(), "no hash was paid");
        let sleeps = sleeps.lock();
        assert_eq!(sleeps.len(), 1);
        assert_eq!(sleeps[0], FINE_STAMP_FLOOR);
    }

    #[test]
    fn a_stamp_that_moves_during_the_wait_is_waited_for_again() {
        let (root, path, stamp) = fresh_file(&[7u8; 100]);
        let clock = TestClock::default();
        clock.pin(Some(stamp));
        let sleeps = no_sleeps();
        let mut env = clock.env(10, &sleeps);
        let moved = Arc::new(AtomicBool::new(false));
        let inner = std::mem::replace(&mut env.sleep, Box::new(|_| {}));
        env.sleep = Box::new(move |wait| {
            if !moved.swap(true, Ordering::SeqCst) {
                // A writer touches the file while the open waits; the new stamp is the real
                // clock's, ahead of the pinned test clock.
                std::fs::write(&path, [8u8; 100]).unwrap();
            }
            inner(wait);
        });
        let snapshot = GraphArtifactSnapshot::capture_with(root.path(), &env).unwrap();
        assert!(file_of(&snapshot, "evidence.bin").racy.is_none());
        assert!(!sleeps.lock().is_empty());
    }

    #[test]
    fn a_stamp_in_the_future_is_hashed_never_waited_for() {
        let (root, _path, stamp) = fresh_file(&[7u8; 100]);
        let clock = TestClock::default();
        clock.pin(Some(stamp - Duration::from_secs(3600)));
        let sleeps = no_sleeps();
        let env = clock.env(10, &sleeps);
        let snapshot = GraphArtifactSnapshot::capture_with(root.path(), &env).unwrap();
        let file = file_of(&snapshot, "evidence.bin");
        let racy = file.racy.as_ref().expect("racy until the clock gets there");
        assert!(racy.settled_after > clock.now() + Duration::from_secs(3000));
        assert!(sleeps.lock().is_empty());
        assert_eq!(file.cached_digest.get().unwrap().size, 100);
    }

    #[test]
    fn a_file_older_than_the_window_pays_neither_hash_nor_wait() {
        let (root, _path, stamp) = fresh_file(b"one");
        let clock = TestClock::default();
        clock.pin(Some(stamp + Duration::from_secs(3600)));
        let sleeps = no_sleeps();
        let env = clock.env(0, &sleeps);
        let snapshot = GraphArtifactSnapshot::capture_with(root.path(), &env).unwrap();
        let file = file_of(&snapshot, "evidence.bin");
        assert!(file.racy.is_none());
        assert!(file.cached_digest.get().is_none());
        assert!(sleeps.lock().is_empty());
    }

    #[test]
    fn an_open_that_keeps_meeting_a_moving_stamp_refuses_after_the_round_bound() {
        let (root, path, stamp) = fresh_file(&[7u8; 100]);
        let clock = TestClock::default();
        clock.pin(Some(stamp));
        let sleeps = no_sleeps();
        let mut env = clock.env(10, &sleeps);
        let counted = Arc::clone(&sleeps);
        // The clock never advances and a writer touches the file during every wait.
        env.sleep = Box::new(move |wait| {
            counted.lock().push(wait);
            std::fs::write(&path, [9u8; 100]).unwrap();
        });
        let verdict = GraphArtifactSnapshot::capture_with(root.path(), &env);
        assert!(verdict.is_err(), "fails closed: the open is refused");
        assert_eq!(sleeps.lock().len(), RACY_WAIT_ROUNDS);
    }

    #[test]
    fn a_future_stamp_stays_pending_and_is_hashed_at_every_check_until_the_clock_gets_there() {
        let (root, _path, stamp) = fresh_file(b"one");
        let clock = TestClock::default();
        clock.pin(Some(stamp - Duration::from_secs(3600)));
        let env = clock.env(RACY_HASH_LIMIT_BYTES, &no_sleeps());
        let snapshot = GraphArtifactSnapshot::capture_with(root.path(), &env).unwrap();
        let file = file_of(&snapshot, "evidence.bin");
        let racy = file.racy.as_ref().unwrap();
        for _ in 0..3 {
            file.sha256_digest().unwrap();
            assert!(racy.pending.load(Ordering::Acquire), "still in the future");
        }
        clock.pin(Some(racy.settled_after));
        file.sha256_digest().unwrap();
        assert!(!racy.pending.load(Ordering::Acquire));
    }

    #[test]
    fn live_path_check_compares_bytes_of_a_pending_racy_file() {
        let (root, path, stamp) = fresh_file(b"one");
        let clock = TestClock::default();
        clock.pin(Some(stamp));
        let env = clock.env(RACY_HASH_LIMIT_BYTES, &no_sleeps());
        let snapshot = GraphArtifactSnapshot::capture_with(root.path(), &env).unwrap();
        // Unchanged: the publisher's check passes whether or not the live open is racy.
        snapshot.verify_live_paths(root.path(), |_| false).unwrap();
        // The same bytes, a later check: still passes.
        std::thread::yield_now();
        snapshot.verify_live_paths(root.path(), |_| false).unwrap();
        // Same length, same identity as far as the live open sees: refused by the bytes.
        let mut snapshot = snapshot;
        std::fs::write(&path, b"two").unwrap();
        adopt_current_identity(&mut snapshot, "evidence.bin");
        assert!(snapshot.verify_live_paths(root.path(), |_| false).is_err());
    }

    #[test]
    fn whole_second_stamps_use_the_two_second_granularity() {
        let identity = |ctime_nanoseconds, modified_nanoseconds| FileIdentity {
            len: 1,
            modified: Some(UNIX_EPOCH + Duration::new(1_000, modified_nanoseconds)),
            device: 1,
            inode: 1,
            links: 1,
            ctime_seconds: 1_000,
            ctime_nanoseconds,
        };
        let now = UNIX_EPOCH + Duration::new(1_001, 0);
        let fine = Duration::from_millis(20);
        let whole = racy_settled_after(&identity(0, 0), now, fine).unwrap();
        assert_eq!(whole, UNIX_EPOCH + Duration::new(1_002, 0));
        let sub_second = racy_settled_after(&identity(5, 0), now, fine);
        assert_eq!(sub_second, None, "ctime has nanoseconds: fine rule");
        let sub_second = racy_settled_after(&identity(0, 5), now, fine);
        assert_eq!(sub_second, None, "mtime has nanoseconds: fine rule");
    }
}
