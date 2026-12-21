//! Private, versioned transfer of exact captured inputs between Unix processes.
//!
//! RTIC0001 uses big-endian u64 counts and byte-string lengths, Unix path bytes,
//! sorted roots/files/directories/bindings, and the existing closure digest.
//! It carries no directory handles, cancellation state, or authority to widen
//! the receiver's roots. The configured native worker is still responsible for
//! capturing every consumed input; this codec cannot prove native I/O coverage.

use super::*;
use std::os::unix::ffi::{OsStrExt, OsStringExt};

mod metadata;
use metadata::MetadataBudget;

const MAGIC: &[u8; 8] = b"RTIC0001";
const UNIX_PATHS: u8 = 1;

/// Independent ceilings for a private captured-input transfer on Unix.
#[derive(Clone, Copy, Debug)]
pub struct TransferLimits {
    /// Maximum encoded payload bytes, including captured file contents.
    pub max_bytes: usize,
    /// Maximum bytes hashed for directory membership and the canonical input
    /// manifest combined. The manifest repeats directory identities per member,
    /// so its cost is bounded separately from the compact wire representation.
    pub max_metadata_bytes: usize,
}

impl Default for TransferLimits {
    fn default() -> Self {
        Self {
            max_bytes: 134_217_728,
            max_metadata_bytes: 134_217_728,
        }
    }
}

fn malformed(message: &str) -> InputError {
    error(InputErrorKind::DependencyUntracked, Path::new(""), message)
}

fn resource(message: &str) -> InputError {
    error(InputErrorKind::ResourceLimit, Path::new(""), message)
}

fn checkpoint(cancel: &Cancellation) -> Result<(), InputError> {
    if cancel.is_cancelled() {
        Err(error(
            InputErrorKind::Cancelled,
            Path::new(""),
            "captured-input transfer cancelled",
        ))
    } else {
        Ok(())
    }
}

fn check_limit(maximum: usize) -> Result<(), InputError> {
    if maximum == 0 || maximum > isize::MAX as usize {
        return Err(error(
            InputErrorKind::InvalidArgument,
            Path::new(""),
            "transfer byte ceiling must be positive and representable",
        ));
    }
    Ok(())
}

struct Writer<'a> {
    bytes: Vec<u8>,
    maximum: Option<usize>,
    cancel: &'a Cancellation,
}

impl Writer<'_> {
    fn write(&mut self, bytes: &[u8]) -> Result<(), InputError> {
        checkpoint(self.cancel)?;
        let total = self
            .bytes
            .len()
            .checked_add(bytes.len())
            .ok_or_else(|| resource("captured-input transfer byte count overflow"))?;
        if self.maximum.is_some_and(|maximum| total > maximum) {
            return Err(resource("captured-input transfer exceeds byte ceiling"));
        }
        self.bytes
            .try_reserve(bytes.len())
            .map_err(|_| resource("cannot allocate captured-input transfer"))?;
        for chunk in bytes.chunks(64 * 1024) {
            checkpoint(self.cancel)?;
            self.bytes.extend_from_slice(chunk);
        }
        Ok(())
    }

    fn count(&mut self, count: usize) -> Result<(), InputError> {
        let count = u64::try_from(count)
            .map_err(|_| resource("captured-input transfer count is not representable"))?;
        self.write(&count.to_be_bytes())
    }

    fn blob(&mut self, bytes: &[u8]) -> Result<(), InputError> {
        self.count(bytes.len())?;
        self.write(bytes)
    }

    fn path(&mut self, path: &Path) -> Result<(), InputError> {
        self.blob(path.as_os_str().as_bytes())
    }
}

struct Reader<'a> {
    remaining: &'a [u8],
    cancel: &'a Cancellation,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], InputError> {
        checkpoint(self.cancel)?;
        if count > self.remaining.len() {
            return Err(malformed("truncated captured-input transfer"));
        }
        let (value, rest) = self.remaining.split_at(count);
        self.remaining = rest;
        Ok(value)
    }

    fn byte(&mut self) -> Result<u8, InputError> {
        Ok(self.take(1)?[0])
    }

    fn count(&mut self, maximum: Option<usize>) -> Result<usize, InputError> {
        let count = u64::from_be_bytes(self.take(8)?.try_into().expect("eight bytes"));
        let count = usize::try_from(count)
            .map_err(|_| resource("captured-input transfer count is not representable"))?;
        if maximum.is_some_and(|maximum| count > maximum) {
            return Err(resource(
                "captured-input transfer count exceeds receiver ceiling",
            ));
        }
        Ok(count)
    }

    fn blob(&mut self, maximum: Option<usize>) -> Result<&'a [u8], InputError> {
        let size = self.count(maximum)?;
        self.take(size)
    }

    fn string(&mut self) -> Result<&'a str, InputError> {
        std::str::from_utf8(self.blob(Some(self.remaining.len()))?)
            .map_err(|_| malformed("captured-input transfer text is not UTF-8"))
    }

    fn path(&mut self) -> Result<PathBuf, InputError> {
        let bytes = self.blob(Some(self.remaining.len()))?;
        if bytes.contains(&0) {
            return Err(malformed("captured-input transfer path contains NUL"));
        }
        let path = PathBuf::from(std::ffi::OsString::from_vec(bytes.to_vec()));
        if !path.is_absolute() {
            return Err(malformed("captured-input transfer path is not absolute"));
        }
        Ok(path)
    }

    fn kind(&mut self) -> Result<SourceKind, InputError> {
        match self.byte()? {
            1 => Ok(SourceKind::File),
            2 => Ok(SourceKind::Directory),
            3 => Ok(SourceKind::Other),
            _ => Err(malformed("unknown captured-input source kind")),
        }
    }
}

fn kind_tag(kind: &str) -> Result<u8, InputError> {
    match kind {
        "file" => Ok(1),
        "directory" => Ok(2),
        "other" => Ok(3),
        "symlink" => Ok(4),
        _ => Err(malformed("unknown captured-input member kind")),
    }
}

fn canonical_path(capture: &InputCapture, path: &Path) -> Result<(), InputError> {
    let normalized: PathBuf = path.components().collect();
    if normalized.as_os_str() != path.as_os_str()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(malformed(
            "captured canonical path has noncanonical spelling",
        ));
    }
    if !capture
        .roots
        .iter()
        .any(|root| path.starts_with(&root.path))
    {
        return Err(error(
            InputErrorKind::RootDenied,
            path,
            "transferred canonical source is outside receiver roots",
        ));
    }
    Ok(())
}

fn next_path<T>(map: &BTreeMap<PathBuf, T>, path: &Path) -> Result<(), InputError> {
    if map
        .last_key_value()
        .is_some_and(|(previous, _)| previous.as_path() >= path)
    {
        return Err(malformed("captured-input paths must be unique and sorted"));
    }
    Ok(())
}

impl InputCapture {
    /// Encode captured bytes and path/membership facts under the capture's policy.
    /// Available on Unix; the private format retains non-UTF-8 path bytes.
    /// This is not a native result, validation certificate, or freshness assertion.
    /// Cancelled or failed capture attempts cannot be exported. Callers retain
    /// ownership of the producer's cancellation token and worker lifetime.
    /// In Enforced mode, metadata hashing and wire encoding each apply their
    /// configured aggregate byte ceiling. ReportOnly retains the same full wire.
    pub fn encode_transfer(&self, limits: TransferLimits) -> Result<Vec<u8>, InputError> {
        self.checkpoint(Path::new(""))?;
        check_limit(limits.max_bytes)?;
        check_limit(limits.max_metadata_bytes)?;
        let mut writer = Writer {
            bytes: Vec::new(),
            maximum: self.resource_policy.allowance(limits.max_bytes),
            cancel: &self.cancel,
        };
        let mut metadata = MetadataBudget::new(
            self.resource_policy.allowance(limits.max_metadata_bytes),
            &self.cancel,
        );
        writer.write(MAGIC)?;
        writer.write(&[UNIX_PATHS])?;
        writer.count(self.roots.len())?;
        for root in &self.roots {
            writer.path(&root.path)?;
        }
        writer.count(self.files.len())?;
        for (path, file) in &self.files {
            writer.path(path)?;
            writer.blob(&file.bytes)?;
            let mut roles = 0;
            for role in &file.roles {
                roles |= match role {
                    InputRole::Catalog => 1,
                    InputRole::Entry => 2,
                    InputRole::Helper => 4,
                };
            }
            writer.write(&[roles])?;
        }
        writer.count(self.directories.len())?;
        for (path, directory) in &self.directories {
            if metadata.hash(&directory.members)? != directory.sha256 {
                return Err(malformed(
                    "captured directory digest disagrees with members",
                ));
            }
            writer.path(path)?;
            writer.count(directory.members.len())?;
            for member in &directory.members {
                writer.blob(member.name.as_bytes())?;
                writer.write(&[kind_tag(member.kind)?])?;
                if member.kind == "symlink" {
                    writer.write(&[kind_tag(member.target_kind)?])?;
                    let target = member
                        .target_uri
                        .as_ref()
                        .and_then(|value| url::Url::parse(value).ok())
                        .and_then(|value| value.to_file_path().ok())
                        .ok_or_else(|| {
                            malformed("captured symlink lacks an absolute target URI")
                        })?;
                    writer.path(&target)?;
                }
            }
        }
        writer.count(self.bindings.len())?;
        for (path, binding) in &self.bindings {
            writer.path(path)?;
            writer.path(&binding.canonical)?;
            writer.write(&[kind_tag(kind_name(binding.kind))?])?;
        }
        writer.blob(metadata.capture_digest(self)?.as_bytes())?;
        checkpoint(&self.cancel)?;
        Ok(writer.bytes)
    }

    /// Restore captured data using only receiver-authorized roots and limits.
    /// Available on Unix. The sender's root identities must match the receiver's
    /// canonical root set exactly; payload paths never create new capabilities.
    /// Byte, record and alias ceilings come from the receiver, and all lengths
    /// are checked before copying their contents. Metadata hashing streams under
    /// an independent aggregate ceiling. Unknown versions, duplicate or
    /// unordered records, inconsistent bindings and trailing bytes are rejected.
    /// Successful receipt rechecks current inputs without replacing captured
    /// bytes. It proves neither complete native I/O capture nor model validation.
    /// The restored capture uses this operation's independent cancellation token.
    pub fn decode_transfer(
        payload: &[u8],
        roots: &[PathBuf],
        limits: CaptureLimits,
        transfer_limits: TransferLimits,
        cancel: Cancellation,
    ) -> Result<Self, InputError> {
        Self::decode_transfer_with_resource_policy(
            payload,
            roots,
            limits,
            transfer_limits,
            ResourcePolicy::Enforced,
            cancel,
        )
    }

    /// Restore inputs with receiver-authorized roots and resource policy.
    /// The private payload cannot supply or change either authorization.
    /// ReportOnly skips configured capture, wire and metadata ceilings; format,
    /// checked counts, root identity, digest and freshness checks still apply.
    pub fn decode_transfer_with_resource_policy(
        payload: &[u8],
        roots: &[PathBuf],
        limits: CaptureLimits,
        transfer_limits: TransferLimits,
        resource_policy: ResourcePolicy,
        cancel: Cancellation,
    ) -> Result<Self, InputError> {
        checkpoint(&cancel)?;
        check_limit(transfer_limits.max_bytes)?;
        check_limit(transfer_limits.max_metadata_bytes)?;
        if resource_policy
            .allowance(transfer_limits.max_bytes)
            .is_some_and(|maximum| payload.len() > maximum)
        {
            return Err(resource("captured-input transfer exceeds byte ceiling"));
        }
        let mut reader = Reader {
            remaining: payload,
            cancel: &cancel,
        };
        let mut metadata = MetadataBudget::new(
            resource_policy.allowance(transfer_limits.max_metadata_bytes),
            &cancel,
        );
        let magic = reader.take(MAGIC.len())?;
        if magic != MAGIC {
            return Err(malformed(&fabric_model::format_id::unsupported_format(
                "captured-input transfer",
                &String::from_utf8_lossy(magic),
                &String::from_utf8_lossy(MAGIC),
            )));
        }
        if reader.byte()? != UNIX_PATHS {
            return Err(malformed(
                "captured-input transfer does not carry Unix byte paths",
            ));
        }
        let mut capture =
            Self::with_resource_policy(roots, limits, resource_policy, cancel.clone())?;
        let root_count = reader.count(Some(capture.roots.len()))?;
        if root_count != capture.roots.len() {
            return Err(error(
                InputErrorKind::RootDenied,
                Path::new(""),
                "transferred root set differs from receiver roots",
            ));
        }
        for root in &capture.roots {
            if reader.path()?.as_os_str() != root.path.as_os_str() {
                return Err(error(
                    InputErrorKind::RootDenied,
                    &root.path,
                    "transferred root identity differs from receiver root",
                ));
            }
        }
        let files = reader.count(resource_policy.allowance(limits.max_records))?;
        checked_records(0, files, Path::new(""))?;
        for _ in 0..files {
            let path = reader.path()?;
            canonical_path(&capture, &path)?;
            next_path(&capture.files, &path)?;
            let contents = reader.blob(remaining_allowance(
                resource_policy.allowance(limits.max_bytes),
                capture.bytes,
                &path,
            )?)?;
            let total_bytes = capture
                .bytes
                .checked_add(contents.len())
                .ok_or_else(|| resource("transferred input byte count overflow"))?;
            let records = checked_records(capture.records, 1, &path)?;
            let role_bits = reader.byte()?;
            if role_bits == 0 || role_bits & !7 != 0 {
                return Err(malformed("transferred file roles are empty or unknown"));
            }
            let roles = [
                (1, InputRole::Catalog),
                (2, InputRole::Entry),
                (4, InputRole::Helper),
            ]
            .into_iter()
            .filter_map(|(mask, role)| (role_bits & mask != 0).then_some(role))
            .collect();
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(contents.len())
                .map_err(|_| resource("cannot allocate transferred input"))?;
            for chunk in contents.chunks(64 * 1024) {
                checkpoint(&cancel)?;
                bytes.extend_from_slice(chunk);
            }
            capture.files.insert(
                path.clone(),
                CapturedFile {
                    bytes: Arc::from(bytes),
                    sha256: digest(contents),
                    uri: uri(&path)?,
                    roles,
                },
            );
            capture.bytes = total_bytes;
            capture.records = records;
        }
        let directories = reader.count(remaining_allowance(
            resource_policy.allowance(limits.max_records),
            capture.records,
            Path::new(""),
        )?)?;
        checked_records(capture.records, directories, Path::new(""))?;
        for _ in 0..directories {
            let path = reader.path()?;
            canonical_path(&capture, &path)?;
            next_path(&capture.directories, &path)?;
            if capture.files.contains_key(&path) {
                return Err(malformed("transferred path is both file and directory"));
            }
            // Directory counts and member counts share the same record ceiling.
            let records = checked_records(capture.records, 1, &path)?;
            let count = reader.count(remaining_allowance(
                resource_policy.allowance(limits.max_records),
                records,
                &path,
            )?)?;
            let records = checked_records(records, count, &path)?;
            let mut members: Vec<Member> = Vec::new();
            for _ in 0..count {
                let name = reader.string()?;
                let member_path = Path::new(name);
                if !matches!(
                    member_path.components().next(),
                    Some(std::path::Component::Normal(_))
                ) || member_path.components().count() != 1
                    || name.contains(['/', '\0'])
                    || members
                        .last()
                        .is_some_and(|previous| previous.name.as_bytes() >= name.as_bytes())
                {
                    return Err(malformed(
                        "transferred directory members must have unique sorted local names",
                    ));
                }
                let name = member_name(name.into(), &path)?;
                let (kind, target_kind, target_uri) = match reader.byte()? {
                    1 => ("file", "file", None),
                    2 => ("directory", "directory", None),
                    3 => ("other", "other", None),
                    4 => {
                        let target_kind = kind_name(reader.kind()?);
                        let target = reader.path()?;
                        canonical_path(&capture, &target)?;
                        ("symlink", target_kind, Some(uri(&target)?))
                    }
                    _ => return Err(malformed("unknown transferred directory member kind")),
                };
                members
                    .try_reserve(1)
                    .map_err(|_| resource("cannot allocate transferred directory member"))?;
                members.push(Member {
                    name,
                    kind,
                    target_kind,
                    target_uri,
                });
            }
            capture.records = records;
            capture.directories.insert(
                path.clone(),
                CapturedDirectory {
                    sha256: metadata.hash(&members)?,
                    uri: uri(&path)?,
                    members,
                },
            );
        }
        let bindings = reader.count(resource_policy.allowance(limits.max_records))?;
        checked_records(0, bindings, Path::new(""))?;
        let mut covered = BTreeSet::new();
        for _ in 0..bindings {
            let path = reader.path()?;
            next_path(&capture.bindings, &path)?;
            let canonical = reader.path()?;
            canonical_path(&capture, &canonical)?;
            let kind = reader.kind()?;
            let present = match kind {
                SourceKind::File => capture.files.contains_key(&canonical),
                SourceKind::Directory => capture.directories.contains_key(&canonical),
                SourceKind::Other => false,
            };
            if !present {
                return Err(malformed(
                    "transferred path binding lacks captured content of its kind",
                ));
            }
            covered.insert(canonical.clone());
            capture.bindings.insert(path, Binding { canonical, kind });
        }
        let captured_paths = capture
            .files
            .len()
            .checked_add(capture.directories.len())
            .ok_or_else(|| resource("captured path count overflow"))?;
        if covered.len() != captured_paths {
            return Err(malformed(
                "transferred content lacks a captured path binding",
            ));
        }
        let expected = reader.string()?;
        if !reader.remaining.is_empty() {
            return Err(malformed("trailing bytes in captured-input transfer"));
        }
        if metadata.capture_digest(&capture)? != expected {
            return Err(malformed(
                "transferred input digest disagrees with captured facts",
            ));
        }
        capture.verify_unchanged()?;
        checkpoint(&cancel)?;
        Ok(capture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_path_codec_preserves_non_utf8_bytes_without_filesystem_assumptions() {
        // macOS on this runner refuses to create this filename. The codec must
        // nevertheless retain Unix byte paths, not perform lossy UTF-8 conversion.
        let path = b"/allowed/source-\xff.yaml";
        let mut wire = (path.len() as u64).to_be_bytes().to_vec();
        wire.extend(path);
        let cancel = Cancellation::default();
        let mut reader = Reader {
            remaining: &wire,
            cancel: &cancel,
        };
        let decoded = reader.path().unwrap();
        assert_eq!(decoded.as_os_str().as_bytes(), path);
        assert!(reader.remaining.is_empty());
        let mut writer = Writer {
            bytes: Vec::new(),
            maximum: Some(wire.len()),
            cancel: &cancel,
        };
        writer.path(&decoded).unwrap();
        assert_eq!(writer.bytes, wire);
    }
}
