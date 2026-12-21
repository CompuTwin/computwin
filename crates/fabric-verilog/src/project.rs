//! Versioned, explicit project inputs. This manifest is build metadata, not a topology.
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

pub use fabric_design::project::{
    GenerationLockDeclaration, InputDigest, Manifest, ParameterValue, ResourceBudgets,
    VendorPinTable, MANIFEST_FORMAT,
};

/// A manifest entry that starts with this prefix names a file or directory of the bundled
/// libraries and specifications, as `bundled:libraries/devices` or
/// `bundled:specifications/illustrative.json`, from a design in any directory (RT-ARCH-808).
/// Only `library_dirs`, `include_dirs` and `specifications` accept it.
pub const BUNDLED_PREFIX: &str = "bundled:";

/// The environment variable that names the bundled tree outright: a directory holding
/// `libraries/` and `specifications/`.
pub const SHARE_ENV: &str = "COMPUTWIN_SHARE";

/// Whether `dir` is a bundled tree.
fn holds_bundled_tree(dir: &Path) -> bool {
    dir.join("libraries").is_dir() && dir.join("specifications").is_dir()
}

/// Where the bundled tree is, by one rule (RT-ARCH-808 finding 8): the directory named by
/// `COMPUTWIN_SHARE` when it is set; otherwise `share/computwin` beside the `bin` directory
/// the binary runs from (the installed package). Developer builds also check their
/// source checkout if those locations are unavailable. A set
/// `COMPUTWIN_SHARE` that is not a bundled tree is an error, never skipped. The error lists
/// every place looked at and how to fix it.
pub fn bundled_root() -> Result<PathBuf> {
    bundled_root_with_source().map(|(root, _)| root)
}

/// Which rule found the bundled tree (RT-ARCH-808 trial 4, finding 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BundledSource {
    /// The directory named by `COMPUTWIN_SHARE`.
    Env,
    /// `share/computwin` beside the `bin` directory of the binary (the installed package).
    InstalledShare,
    /// The checkout the binary was built in, a compile-time path. A binary copied elsewhere on
    /// the machine that built it still resolves here and reads the checkout's files, not a
    /// package: it follows every edit of that checkout and breaks when the checkout moves.
    BuildCheckout,
}

impl BundledSource {
    /// One sentence naming the rule, for the first line of `library list` and `-v`.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Env => "from COMPUTWIN_SHARE",
            Self::InstalledShare => "from share/computwin beside this binary's bin directory",
            Self::BuildCheckout => {
                "from the checkout this binary was built in, not an installed package; for a \
                 copied binary set COMPUTWIN_SHARE to a directory that holds libraries/ and \
                 specifications/"
            }
        }
    }
}

/// [`bundled_root`] with the rule that found the tree.
///
/// Developer builds may use the build checkout as a final fallback. Published
/// binaries ship their own data and must never embed a path to the CI checkout.
pub fn bundled_root_with_source() -> Result<(PathBuf, BundledSource)> {
    find_bundled_tree(
        std::env::var_os(SHARE_ENV),
        std::env::current_exe().ok(),
        option_env!("COMPUTWIN_RELEASE_VERSION")
            .is_none()
            .then(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")),
    )
    .map_err(anyhow::Error::msg)
}

/// [`bundled_root`] with its three inputs given: the `COMPUTWIN_SHARE` value, the binary's path
/// and the build checkout. The error text says where it looked and how to fix it.
pub fn locate_bundled_root(
    share: Option<std::ffi::OsString>,
    exe: Option<PathBuf>,
    checkout: PathBuf,
) -> std::result::Result<PathBuf, String> {
    locate_bundled_tree(share, exe, checkout).map(|(root, _)| root)
}

/// [`locate_bundled_root`] with the rule that found the tree.
pub fn locate_bundled_tree(
    share: Option<std::ffi::OsString>,
    exe: Option<PathBuf>,
    checkout: PathBuf,
) -> std::result::Result<(PathBuf, BundledSource), String> {
    find_bundled_tree(share, exe, Some(checkout))
}

fn find_bundled_tree(
    share: Option<std::ffi::OsString>,
    exe: Option<PathBuf>,
    checkout: Option<PathBuf>,
) -> std::result::Result<(PathBuf, BundledSource), String> {
    const FIX: &str = "the installed package keeps them in share/computwin beside bin; for a binary \
                       copied elsewhere, set COMPUTWIN_SHARE to a directory that holds libraries/ \
                       and specifications/ (the package's share/computwin or a repository checkout)";
    if let Some(share) = share.filter(|share| !share.is_empty()) {
        let dir = PathBuf::from(&share);
        return if holds_bundled_tree(&dir) {
            Ok((dir.canonicalize().unwrap_or(dir), BundledSource::Env))
        } else {
            Err(format!(
                "the bundled libraries and specifications are not found: {SHARE_ENV}={} does not \
                 hold libraries/ and specifications/; point it at a directory that does, or unset it",
                dir.display()
            ))
        };
    }
    let mut looked = vec![format!("{SHARE_ENV} (not set)")];
    let beside = exe
        .as_ref()
        .and_then(|exe| exe.canonicalize().ok())
        .and_then(|exe| Some(exe.parent()?.parent()?.join("share/computwin")));
    match &beside {
        Some(beside) if holds_bundled_tree(beside) => {
            return Ok((beside.clone(), BundledSource::InstalledShare))
        }
        Some(beside) => looked.push(format!(
            "{} (beside the bin directory of this binary; it has no libraries/ and specifications/)",
            beside.display()
        )),
        None => looked.push("share/computwin beside this binary (its path is unknown)".into()),
    }
    if let Some(checkout) = checkout {
        if let Some(root) = checkout
            .canonicalize()
            .ok()
            .filter(|dir| holds_bundled_tree(dir))
        {
            return Ok((root, BundledSource::BuildCheckout));
        }
        looked.push(format!(
            "{} (the checkout this binary was built in; absent or without libraries/ and specifications/)",
            checkout.display()
        ));
    }
    Err(format!(
        "the bundled libraries and specifications are not found. Looked in: {}. To fix: {FIX}",
        looked.join("; ")
    ))
}

/// The specification files (relative to `specifications/` of the bundled tree `root`) that
/// define the specification id `spec`, at most three; read from the tree, not from a table.
pub fn bundled_specification_files(root: &Path, spec: &str) -> Vec<String> {
    fn walk(dir: &Path, base: &Path, needle: &str, found: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries = entries.filter_map(|entry| entry.ok()).collect::<Vec<_>>();
        entries.sort_by_key(|entry| entry.path());
        for entry in entries {
            if found.len() >= 3 {
                return;
            }
            let path = entry.path();
            if path.is_dir() {
                walk(&path, base, needle, found);
            } else if path.extension().is_some_and(|ext| ext == "json")
                && std::fs::read_to_string(&path).is_ok_and(|text| text.contains(needle))
            {
                if let Ok(relative) = path.strip_prefix(base) {
                    found.push(relative.to_string_lossy().into_owned());
                }
            }
        }
    }
    let base = root.join("specifications");
    let mut found = Vec::new();
    walk(&base, &base, &format!("\"{spec}\""), &mut found);
    found
}

/// The path of a manifest entry: `name` below the project `root`, or below the bundled tree
/// when it starts with [`BUNDLED_PREFIX`] and `shared` allows it.
pub fn declared_path(root: &Path, name: &str, shared: bool) -> Result<PathBuf> {
    let Some(rest) = name.strip_prefix(BUNDLED_PREFIX).filter(|_| shared) else {
        return Ok(root.join(name));
    };
    ensure!(
        !rest.is_empty()
            && Path::new(rest)
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "a bundled path is relative to the bundled tree and has no '..' or leading '/': {name}"
    );
    Ok(bundled_root()?.join(rest))
}

/// A validated project and its explicitly permitted source roots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub root: PathBuf,
    pub manifest_path: PathBuf,
    pub manifest_sha256: String,
    pub manifest: Manifest,
    pub source_files: Vec<PathBuf>,
    pub include_roots: Vec<PathBuf>,
    pub library_roots: Vec<PathBuf>,
    pub generation_lock_inputs: Vec<InputDigest>,
}

/// Map only explicitly bundled inputs to their manifest namespace. Resolving each
/// declared root also covers packages that install their libraries via symlinks.
pub struct SourceLabels<'a> {
    root: &'a Path,
    bundled: Vec<(PathBuf, &'a str)>,
}

impl<'a> SourceLabels<'a> {
    pub fn relative_to(root: &'a Path) -> Self {
        Self {
            root,
            bundled: Vec::new(),
        }
    }

    pub fn label(&self, input: &Path) -> Option<String> {
        for (root, name) in &self.bundled {
            if let Ok(suffix) = input.strip_prefix(root) {
                return Path::new(name)
                    .join(suffix)
                    .to_str()
                    .map(|s| s.trim_end_matches('/').to_owned());
            }
        }
        project_relative(self.root, input)
    }
}

impl Project {
    /// Preserve the spelling of declared bundled inputs when serializing evidence.
    /// Continue using absolute paths for I/O and digest validation.
    pub fn source_labels(&self) -> Result<SourceLabels<'_>> {
        let mut bundled = Vec::new();
        for name in self
            .manifest
            .library_dirs
            .iter()
            .chain(&self.manifest.include_dirs)
            .chain(&self.manifest.specifications)
            .filter(|name| name.starts_with(BUNDLED_PREFIX))
        {
            let path = declared_path(&self.root, name, true)?.canonicalize()?;
            bundled.push((path, name.as_str()));
        }
        // A more specific declaration wins, independent of manifest ordering.
        bundled.sort_by(|(a, x), (b, y)| {
            b.components()
                .count()
                .cmp(&a.components().count())
                .then(x.cmp(y))
        });
        bundled.dedup();
        Ok(SourceLabels {
            root: &self.root,
            bundled,
        })
    }

    /// Bind both parsed configuration and resolved roots to the declared manifest.
    /// Callers choose authored domains separately; they cannot edit this loaded
    /// configuration while retaining evidence for a different manifest.
    pub fn verify_configuration(&self) -> Result<()> {
        let current = Self::read_manifest(&self.manifest_path, Some(&self.manifest_sha256))?;
        ensure!(
            self.manifest_sha256 == current.manifest_sha256,
            "project manifest changed after loading"
        );
        ensure!(
            *self == current,
            "project configuration differs from declared manifest"
        );
        Ok(())
    }

    /// Open `design.json` directly, or discover it next to an explicitly listed `.v` input.
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        Self::read_manifest(path.as_ref(), None)
    }

    /// Reopen the exact manifest bytes recorded by a historical producer.
    pub fn load_for_replay(path: &Path, manifest_sha256: &str) -> Result<Self> {
        let project = Self::read_manifest(path, Some(manifest_sha256))?;
        ensure!(
            project.manifest_sha256 == manifest_sha256,
            "source manifest differs from the sealed source digest"
        );
        Ok(project)
    }

    fn read_manifest(path: &Path, replay_digest: Option<&str>) -> Result<Self> {
        let path = path
            .canonicalize()
            .with_context(|| format!("missing project input {}", path.display()))?;
        let is_hdl = path.extension().is_some_and(|s| s == "v");
        let manifest_path = if is_hdl {
            path.with_file_name("design.json")
        } else {
            path.clone()
        };
        // The root cause names the manifest, what it is and how to make one (RT-ARCH-808
        // finding 23), because every surface prints the root cause first.
        let manifest_path = manifest_path.canonicalize().map_err(|_| {
            anyhow::anyhow!(
                "missing adjacent design.json {}: design.json is the design manifest, a JSON file beside design.v that names the top module, the sources, the library and specification files and the constraints; \
                 `computwin init DIR` writes a runnable one (`computwin validate --help` lists its fields)",
                manifest_path.display()
            )
        })?;
        let manifest_bytes = read_bytes(&manifest_path)?;
        let manifest_sha256 = format!("{:x}", Sha256::digest(&manifest_bytes));
        // XIAO w2 (RT-ARCH-771): the root cause names the file, because
        // every surface prints the root cause first.
        let invalid = |error: &dyn std::fmt::Display| {
            anyhow::anyhow!(
                "{}: invalid design manifest: {error}",
                manifest_path.display()
            )
        };
        let mut document: serde_json::Value =
            serde_json::from_slice(&manifest_bytes).map_err(|error| invalid(&error))?;
        // The format is checked before any other field: a missing or wrong one names the
        // accepted value at once (RT-ARCH-808 finding 22).
        match document.get("format") {
            None => bail!(
                "{}: invalid design manifest: missing field \"format\"; the accepted value is \"{}\"",
                manifest_path.display(),
                MANIFEST_FORMAT
            ),
            Some(format) => fabric_design::project::check_manifest_format(
                "design manifest",
                format.as_str().unwrap_or(&format.to_string()),
            )
            .map_err(|message| anyhow::anyhow!("{}: {message}", manifest_path.display()))?,
        }
        if replay_digest == Some(manifest_sha256.as_str()) {
            if let Some(budgets) = document
                .get_mut("resource_budgets")
                .and_then(|v| v.as_object_mut())
            {
                if let Some(retired) = budgets.remove("elaboration_instances") {
                    ensure!(
                        retired.as_u64().is_some_and(|n| n > 0),
                        "invalid historical instance limit"
                    );
                }
            }
        }
        let manifest: Manifest =
            serde_json::from_value(document).map_err(|error| invalid(&error))?;
        ensure!(
            !manifest.top.is_empty() && !manifest.sources.is_empty(),
            "explicit top and nonempty ordered sources are required"
        );
        identifier(&manifest.top)?;
        for name in manifest
            .parameters
            .keys()
            .chain(manifest.parameter_domains.keys())
            .chain(manifest.defines.keys())
        {
            identifier(name)?;
        }
        for (name, domain) in &manifest.parameter_domains {
            ensure!(
                !manifest.parameters.contains_key(name),
                "parameter {name} is both fixed and a domain"
            );
            ensure!(!domain.is_empty(), "parameter domain {name} is empty");
            let mut unique = std::collections::BTreeSet::new();
            for value in domain {
                ensure!(
                    std::mem::discriminant(value) == std::mem::discriminant(&domain[0]),
                    "parameter domain {name} mixes integer and string values"
                );
                ensure!(
                    unique.insert(value),
                    "parameter domain {name} contains duplicate values"
                );
            }
        }
        manifest
            .resource_budgets
            .validate()
            .map_err(anyhow::Error::msg)?;
        for value in manifest.defines.values() {
            ensure!(
                !value.contains(['\n', '\r', '\0']),
                "multiline macro definitions are unsupported"
            );
        }
        let root = manifest_path.parent().unwrap().to_path_buf();
        let resolve_with = |name: &String, shared: bool| -> Result<PathBuf> {
            ensure!(
                !Path::new(name).is_absolute(),
                "manifest paths must be relative: {name}"
            );
            // RT-ARCH-771: the manifest entry leads the root cause, so the
            // first line of the error names the missing file.
            declared_path(&root, name, shared)?
                .canonicalize()
                .map_err(|source| {
                    anyhow::Error::new(MissingDeclaredInput {
                        name: name.clone(),
                        source,
                    })
                })
        };
        let resolve = |name: &String| resolve_with(name, false);
        let resolve_shared = |name: &String| resolve_with(name, true);
        let source_files = manifest
            .sources
            .iter()
            .map(resolve)
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            source_files.iter().all(|p| p.is_file()),
            "source inputs must be files"
        );
        ensure!(
            source_files
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                == source_files.len(),
            "duplicate source input"
        );
        if is_hdl {
            ensure!(
                source_files.contains(&path),
                "HDL entry point is not listed in adjacent design.json"
            );
        }
        let include_roots = manifest
            .include_dirs
            .iter()
            .map(resolve_shared)
            .collect::<Result<Vec<_>>>()?;
        let library_roots = manifest
            .library_dirs
            .iter()
            .map(resolve_shared)
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            include_roots
                .iter()
                .chain(&library_roots)
                .all(|p| p.is_dir()),
            "include/library roots must be directories"
        );
        for file in &manifest.specifications {
            ensure!(
                resolve_shared(file)?.is_file(),
                "specification/constraint input must be a file: {file}"
            );
        }
        for file in &manifest.constraints {
            ensure!(
                resolve(file)?.is_file(),
                "specification/constraint input must be a file: {file}"
            );
        }
        let mut tabled = std::collections::BTreeSet::new();
        for table in &manifest.vendor_pin_tables {
            ensure!(
                !table.specification.is_empty(),
                "a vendor_pin_tables entry names no specification"
            );
            ensure!(
                tabled.insert(table.specification.as_str()),
                "vendor pin table for specification {} is declared more than once",
                table.specification
            );
            ensure!(
                resolve(&table.path)?.is_file(),
                "vendor pin table must be a file: {}",
                table.path
            );
        }
        let generation_lock_inputs = load_generation_lock_inputs(&manifest_path, &manifest)?;
        Ok(Self {
            root,
            manifest_path,
            manifest_sha256,
            manifest,
            source_files,
            include_roots,
            library_roots,
            generation_lock_inputs,
        })
    }

    /// Declared HDL roots include each explicit source's parent, never the ambient CWD.
    pub fn allows_source(&self, path: &Path) -> bool {
        self.source_files
            .iter()
            .filter_map(|p| p.parent())
            .chain(self.include_roots.iter().map(PathBuf::as_path))
            .chain(self.library_roots.iter().map(PathBuf::as_path))
            .any(|root| path.starts_with(root))
    }

    /// Files that affect authoring beyond the HDL dependency closure.
    pub fn supporting_inputs(&self) -> Result<Vec<PathBuf>> {
        let mut files = vec![self.manifest_path.clone()];
        for name in &self.manifest.specifications {
            files.push(declared_path(&self.root, name, true)?.canonicalize()?);
        }
        for name in &self.manifest.constraints {
            files.push(self.root.join(name).canonicalize()?);
        }
        for table in &self.manifest.vendor_pin_tables {
            files.push(self.root.join(&table.path).canonicalize()?);
        }
        let current = load_generation_lock_inputs(&self.manifest_path, &self.manifest)?;
        ensure!(
            current == self.generation_lock_inputs,
            "generation lock inputs changed after loading"
        );
        files.extend(current.into_iter().map(|input| input.path));
        files.sort();
        files.dedup();
        Ok(files)
    }
}

fn load_generation_lock_inputs(
    manifest_path: &Path,
    manifest: &Manifest,
) -> Result<Vec<InputDigest>> {
    use fabric_design::generation_lock::{parse_generation_lock, validate_lock_declaration};

    let manifest_root = manifest_path
        .parent()
        .context("design manifest has no parent")?;
    let mut lock_paths = std::collections::BTreeSet::new();
    let mut inputs = BTreeMap::<PathBuf, InputDigest>::new();
    for declaration in &manifest.generation_locks {
        validate_lock_declaration(&declaration.path, &declaration.root)?;
        let declared_root = canonical_without_alias(
            &manifest_root.join(&declaration.root),
            "generation lock root",
        )?;
        ensure!(
            declared_root.is_dir(),
            "generation lock root must be a directory"
        );
        let lock_path = canonical_without_alias(
            &manifest_root.join(&declaration.path),
            "generation lock path",
        )?;
        ensure!(
            lock_path.is_file() && lock_path.starts_with(&declared_root),
            "generation lock must be a file inside its declared root"
        );
        ensure!(
            lock_paths.insert(lock_path.clone()),
            "duplicate generation lock declaration {}",
            declaration.path
        );
        let (lock_digest, lock_bytes) = read_input(&lock_path)?;
        insert_bound_input(&mut inputs, lock_digest)?;
        for file in parse_generation_lock(&lock_bytes)? {
            let path = canonical_without_alias(
                &declared_root.join(&file.path),
                "generation lock referenced file",
            )?;
            ensure!(
                path.is_file() && path.starts_with(&declared_root),
                "generation lock reference escapes its declared root: {}",
                file.path
            );
            ensure!(
                path != lock_path,
                "generation lock cannot name itself as a referenced file"
            );
            let (digest, bytes) = read_input(&path)?;
            file.verify(&bytes)?;
            insert_bound_input(&mut inputs, digest)?;
        }
    }
    Ok(inputs.into_values().collect())
}

fn insert_bound_input(
    inputs: &mut BTreeMap<PathBuf, InputDigest>,
    input: InputDigest,
) -> Result<()> {
    if let Some(previous) = inputs.insert(input.path.clone(), input.clone()) {
        ensure!(
            previous == input,
            "conflicting generation lock digest for {}",
            input.path.display()
        );
    }
    Ok(())
}

/// Normalize `.` and `..` without consulting the filesystem, then require the
/// filesystem identity to be exactly that path. This rejects every symlink
/// alias so captured POSIX identities can reproduce the same relation.
fn canonical_without_alias(path: &Path, field: &str) -> Result<PathBuf> {
    let lexical = normalize_absolute(path)?;
    let canonical = path
        .canonicalize()
        .with_context(|| format!("missing {field} {}", path.display()))?;
    ensure!(
        lexical == canonical,
        "{field} uses a symlink alias: {}",
        path.display()
    );
    Ok(canonical)
}

fn normalize_absolute(path: &Path) -> Result<PathBuf> {
    ensure!(
        path.is_absolute(),
        "generation lock resolution must be absolute"
    );
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                normalized.push(component.as_os_str())
            }
            Component::CurDir => {}
            Component::ParentDir => {
                ensure!(
                    normalized.pop(),
                    "generation lock path escapes filesystem root"
                );
            }
        }
    }
    Ok(normalized)
}

pub(crate) fn identifier(value: &str) -> Result<()> {
    let mut chars = value.chars();
    ensure!(
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$'),
        "expected an ordinary HDL identifier, got {value:?}"
    );
    Ok(())
}

/// Hash a real file's bytes, not a source name or timestamp.
/// `document` relative to the project `root`, with `..` segments for shared
/// sources outside it, joined with `/`. Diagnostics never carry a host or
/// checkout path (RT-ARCH-337). `None` unless both paths are absolute and the
/// document is a normal path below the common ancestor.
pub fn project_relative(root: &Path, document: &Path) -> Option<String> {
    use std::path::Component;
    if !root.is_absolute() || !document.is_absolute() {
        return None;
    }
    let root: Vec<_> = root.components().collect();
    let document: Vec<_> = document.components().collect();
    let common = root
        .iter()
        .zip(&document)
        .take_while(|(left, right)| left == right)
        .count();
    let mut segments = vec![".."; root.len() - common];
    for component in &document[common..] {
        match component {
            Component::Normal(name) => segments.push(name.to_str()?),
            _ => return None,
        }
    }
    (document.len() > common).then(|| segments.join("/"))
}

pub fn digest(path: &Path) -> Result<InputDigest> {
    Ok(read_input(path)?.0)
}

/// [`digest`] of a project input: an unreadable file also carries its
/// project-relative label, so diagnostics can cite it as a source reference.
pub fn project_digest(root: &Path, path: &Path) -> Result<InputDigest> {
    digest(path).map_err(|error| match error.downcast::<UnreadableInput>() {
        Ok(mut unreadable) => {
            unreadable.label = project_relative(root, &unreadable.path);
            unreadable.into()
        }
        Err(error) => error,
    })
}

/// A declared manifest input that cannot be opened (RT-ARCH-771). The message
/// leads with the manifest entry, so the root cause names the file, and the
/// io::Error is kept so callers can tell a missing input (re-elaboration
/// unavailable) from a broken one.
#[derive(Debug)]
pub struct MissingDeclaredInput {
    /// The manifest entry as written.
    pub name: String,
    pub source: std::io::Error,
}
impl std::fmt::Display for MissingDeclaredInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "missing declared input {}: {}", self.name, self.source)?;
        // A bundled: entry says whether the bundled tree was found, where, and what the
        // subtree asked for holds (RT-ARCH-808 finding 26).
        if let Some(rest) = self.name.strip_prefix(BUNDLED_PREFIX) {
            match bundled_root() {
                Ok(root) => write!(f, "; {}", describe_bundled_miss(&root, rest))?,
                Err(error) => write!(f, "; {error}")?,
            }
        }
        Ok(())
    }
}
// The io::Error text is already in the message; it is reachable through the
// `source` field rather than `Error::source`, so chains do not print it twice.
impl std::error::Error for MissingDeclaredInput {}

/// Entries listed for a missing bundled path, at most.
const BUNDLED_LISTING_LIMIT: usize = 15;

/// For a missing `rest` below the bundled tree at `root`: the tree was found there, and the
/// nearest directory above the missing entry holds these entries.
fn describe_bundled_miss(root: &Path, rest: &str) -> String {
    let mut shown = PathBuf::new();
    for part in Path::new(rest).components() {
        if !root.join(&shown).join(part).is_dir() {
            break;
        }
        shown.push(part);
    }
    let mut entries = fs::read_dir(root.join(&shown))
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if entry.path().is_dir() {
                        format!("{name}/")
                    } else {
                        name
                    }
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    entries.sort();
    let more = entries.len().saturating_sub(BUNDLED_LISTING_LIMIT);
    entries.truncate(BUNDLED_LISTING_LIMIT);
    let place = if shown.as_os_str().is_empty() {
        "the bundled tree".to_owned()
    } else {
        format!("bundled:{}", shown.display())
    };
    format!(
        "the bundled tree was found at {} but has no {rest}; {place} holds: {}{}",
        root.display(),
        entries.join(", "),
        if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        }
    )
}

/// A declared input that exists but cannot be read (XIAO w2, RT-ARCH-771):
/// a host or permission problem, not a design defect, so callers report it as
/// an environment error. The message leads with the file.
#[derive(Debug)]
pub struct UnreadableInput {
    pub path: PathBuf,
    /// The file's project-relative label, when it was read as a project
    /// input (XIAO w3: the environment error names it as its source ref).
    pub label: Option<String>,
    pub source: std::io::Error,
}
impl std::fmt::Display for UnreadableInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: cannot read: {}", self.path.display(), self.source)
    }
}
// As for MissingDeclaredInput, the io::Error text is already in the message.
impl std::error::Error for UnreadableInput {}

/// Read a file, naming it in the error when it cannot be read.
pub fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|source| {
        UnreadableInput {
            path: path.to_owned(),
            label: None,
            source,
        }
        .into()
    })
}

/// Read once and hash the exact bytes returned to the parser.
pub fn read_input(path: &Path) -> Result<(InputDigest, Vec<u8>)> {
    let path = path.canonicalize()?;
    if !path.is_file() {
        bail!("input is not a regular file: {}", path.display());
    }
    let bytes = read_bytes(&path)?;
    let digest = InputDigest {
        sha256: format!("{:x}", Sha256::digest(&bytes)),
        path,
    };
    Ok((digest, bytes))
}

#[cfg(test)]
mod bundled_tests {
    use super::*;

    fn tree(dir: &Path) {
        fs::create_dir_all(dir.join("libraries")).unwrap();
        fs::create_dir_all(dir.join("specifications")).unwrap();
    }

    #[test]
    fn the_bundled_tree_is_found_by_environment_then_install_layout_then_checkout() {
        let root = tempfile::tempdir().unwrap();
        let (env, install, checkout) = (
            root.path().join("env"),
            root.path().join("install"),
            root.path().join("checkout"),
        );
        let exe = install.join("bin/computwin");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, "").unwrap();
        for dir in [&env, &install.join("share/computwin"), &checkout] {
            tree(dir);
        }
        let find = |share: Option<&Path>| {
            locate_bundled_root(
                share.map(|dir| dir.as_os_str().to_owned()),
                Some(exe.clone()),
                checkout.clone(),
            )
        };
        let canonical = |dir: &Path| dir.canonicalize().unwrap();
        assert_eq!(find(Some(&env)).unwrap(), canonical(&env));
        assert_eq!(
            find(None).unwrap(),
            canonical(&install.join("share/computwin"))
        );
        fs::remove_dir_all(install.join("share")).unwrap();
        assert_eq!(find(None).unwrap(), canonical(&checkout));
        // A set variable that is not a bundled tree is an error, not a fallback.
        let bad = root.path().join("empty");
        fs::create_dir(&bad).unwrap();
        let error = find(Some(&bad)).unwrap_err();
        assert!(
            error.contains("COMPUTWIN_SHARE=") && error.contains("does not hold"),
            "{error}"
        );
    }

    #[test]
    fn the_rule_that_found_the_bundled_tree_is_reported() {
        let root = tempfile::tempdir().unwrap();
        let tree = |dir: &Path| {
            fs::create_dir_all(dir.join("libraries")).unwrap();
            fs::create_dir_all(dir.join("specifications")).unwrap();
        };
        let checkout = root.path().join("checkout");
        tree(&checkout);
        let exe = root.path().join("copy/bin/computwin");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, "").unwrap();
        let (_, source) = locate_bundled_tree(None, Some(exe.clone()), checkout.clone()).unwrap();
        assert_eq!(source, BundledSource::BuildCheckout);
        assert!(source.describe().contains("not an installed package"));
        tree(&root.path().join("copy/share/computwin"));
        let (_, source) = locate_bundled_tree(None, Some(exe.clone()), checkout.clone()).unwrap();
        assert_eq!(source, BundledSource::InstalledShare);
        let share = root.path().join("share");
        tree(&share);
        let (_, source) =
            locate_bundled_tree(Some(share.into_os_string()), Some(exe), checkout).unwrap();
        assert_eq!(source, BundledSource::Env);
    }

    #[test]
    fn a_packaged_binary_only_checks_installed_and_explicit_roots() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("bin/computwin");
        fs::create_dir(exe.parent().unwrap()).unwrap();
        fs::write(&exe, "").unwrap();

        let error = find_bundled_tree(None, Some(exe.clone()), None).unwrap_err();
        assert!(error.contains("share/computwin"));
        assert!(!error.contains("the checkout this binary was built in"));

        tree(&dir.path().join("share/computwin"));
        let (_, source) = find_bundled_tree(None, Some(exe.clone()), None).unwrap();
        assert_eq!(source, BundledSource::InstalledShare);
        let override_dir = dir.path().join("override");
        tree(&override_dir);
        let (_, source) =
            find_bundled_tree(Some(override_dir.into_os_string()), Some(exe), None).unwrap();
        assert_eq!(source, BundledSource::Env);
    }

    #[test]
    fn a_missing_bundled_tree_lists_where_it_looked_and_how_to_fix_it() {
        let root = tempfile::tempdir().unwrap();
        let exe = root.path().join("trial/computwin");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, "").unwrap();
        let error =
            locate_bundled_root(None, Some(exe), root.path().join("no-checkout")).unwrap_err();
        for needle in [
            "not found",
            "COMPUTWIN_SHARE (not set)",
            "share/computwin (beside the bin directory of this binary",
            "no-checkout (the checkout this binary was built in",
            "set COMPUTWIN_SHARE to a directory that holds libraries/ and specifications/",
        ] {
            assert!(error.contains(needle), "{needle}: {error}");
        }
    }
}
