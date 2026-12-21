//! Pinned Yosys elaboration without synthesis, flattening or inventory pruning.
use crate::{
    identity::{HierarchyPath, PathSegment},
    project::{digest, ParameterValue, Project},
};
use anyhow::{bail, ensure, Context, Result};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

static SELF_LAUNCH_YOSYS: AtomicBool = AtomicBool::new(false);

/// Opt this process into self-launching `<current_exe> __yosys ...` when `COMPUTWIN_YOSYS` is unset.
pub fn enable_self_launch_yosys() {
    SELF_LAUNCH_YOSYS.store(true, Ordering::Release);
}

/// The structural profile. Tool upgrades need conformance evidence.
pub const PROFILE: &str = "computwin.verilog-2005.v1";
/// The `tool_version` evidence of a design elaborated by the native front end.
pub const NATIVE_TOOL_VERSION: &str = "computwin native front end 1 (Yosys 0.70 contract)";
pub const YOSYS_VERSION: &str = "Yosys 0.70 (git sha1 28ba3cb92,";

/// The native profile excludes identities emitted by the retired WebAssembly build.
/// Compiler/build details are retained verbatim in evidence, but do not change
/// the admitted upstream release and commit.
pub fn is_supported_yosys_version(version: &str) -> bool {
    let lower = version.to_ascii_lowercase();
    version.starts_with(YOSYS_VERSION)
        && !lower.contains("yowasp")
        && !lower.contains("wasi")
        && !lower.contains("wasm")
}

/// The recorded `tool_version` of an elaboration is the front end that produced it: the native
/// front end's identity, or the pinned Yosys build line when Yosys elaborated (fallback or forced).
pub fn is_supported_front_end(tool_version: &str) -> bool {
    tool_version == NATIVE_TOOL_VERSION || is_supported_yosys_version(tool_version)
}

use crate::block_tree::BlockTree;
pub use fabric_design::ir::{
    Bit, Bits, Cell, CellDeclaration, ElaboratedDesign, Evidence, GenerateDeclaration, Instance,
    Module, ModuleDeclaration, Net, Port, Run,
};

/// An elaborated design up to its block tree (RT-ARCH-814 step 4b): everything
/// [`ElaboratedDesign`] holds except the flat instance list, plus the net classes per module type.
/// [`BlockDesign::expand`] produces the flat design.
#[derive(Debug, Clone)]
pub struct BlockDesign {
    pub top: String,
    pub modules: BTreeMap<String, Module>,
    pub declarations: BTreeMap<String, ModuleDeclaration>,
    pub tree: BlockTree,
    pub nets: crate::net_classes::NetClasses,
    /// The term view of the design: present only when the native front end elaborated it.
    pub terms: Option<fabric_design::ir::Attachment>,
    pub evidence: Evidence,
}

impl BlockDesign {
    /// Give generated cells consecutive numeric slots within each module type.
    /// Reorder the matching net attachments by the same permutation.
    pub fn order_term_cells(&mut self) -> Result<()> {
        for (name, block) in &mut self.tree.types {
            if block.cells.len() < 2
                || !block.cells.iter().any(|cell| {
                    cell.segments
                        .iter()
                        .any(|part| matches!(part, PathSegment::Generate { index: Some(_), .. }))
                })
            {
                continue;
            }
            let nets = &mut self
                .nets
                .types
                .get_mut(name)
                .context("module net classes")?
                .cells;
            ensure!(
                block.cells.len() == nets.len()
                    && block
                        .cells
                        .iter()
                        .zip(nets.iter())
                        .all(|(cell, nets)| cell.local_name == nets.name),
                "block and net cell orders differ for module {name}"
            );
            let mut cells: Vec<_> = std::mem::take(&mut block.cells)
                .into_iter()
                .zip(std::mem::take(nets))
                .map(|(cell, nets)| (HierarchyPath(cell.segments.clone()).canonical(), cell, nets))
                .collect();
            cells.sort_unstable_by(|a, b| {
                fabric_model::path_order::compare_paths(&a.0, &b.0)
                    .then_with(|| a.1.local_name.cmp(&b.1.local_name))
            });
            (block.cells, *nets) = cells
                .into_iter()
                .map(|(_, cell, nets)| (cell, nets))
                .unzip();
        }
        Ok(())
    }

    /// Give this design (the structure of `original` with types derived or dropped, RT-ARCH-1017)
    /// the term view of `original` with a term for each type in `derived` (derived name to the
    /// type it derives from); without a term view in `original` it has none either.
    pub fn derive_terms_from(
        &mut self,
        original: &BlockDesign,
        derived: &BTreeMap<String, String>,
    ) {
        let live = |name: &str| self.tree.types.contains_key(name);
        let view = original
            .terms
            .as_ref()
            .and_then(|t| t.get::<crate::native::TermDesign>())
            .map(|view| view.with_derived(derived, &live));
        self.terms = view.map(fabric_design::ir::Attachment::new);
    }

    /// The flat design: the instance list of the tree, within `max_expansion` instances.
    pub fn expand(self, max_expansion: usize) -> Result<ElaboratedDesign> {
        let instances = self.tree.expand(max_expansion)?;
        fabric_model::stage_timing::mark(&format!("walk_flatten instances={}", instances.len()));
        // The types decide almost every design (RT-ARCH-814 slice 1c.1); a body that could collide
        // gets the flat check, which also words the error and finds its first instance.
        if !self.tree.identities_are_distinct() {
            reject_colliding_identities(&instances)?;
        }
        fabric_model::stage_timing::mark("identity_check");
        Ok(ElaboratedDesign {
            top: self.top,
            modules: self.modules,
            declarations: self.declarations,
            instances,
            terms: self.terms,
            evidence: self.evidence,
        })
    }
}

/// [`Elaborator::elaborate_blocks`] never builds the instances, so a design the tree cannot prove
/// distinct is refused; [`BlockDesign::expand`] runs the flat check on it instead.
fn require_distinct_identities(tree: &BlockTree) -> Result<()> {
    ensure!(
        tree.identities_are_distinct(),
        "elaboration needs the flat identity check: a module body could give two instances one canonical identity"
    );
    Ok(())
}

/// A typed deterministic elaboration budget stop (output size, depth or instance
/// count). It is a resource-limit result, never a design or infeasibility verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElaborationBudgetExceeded(pub String);
impl std::fmt::Display for ElaborationBudgetExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ElaborationBudgetExceeded {}

/// A Yosys run that exited unsuccessfully, with its complete log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YosysFailure {
    pub label: String,
    pub log: String,
}

/// The one fatal Yosys error for a module that is instantiated and defined nowhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingModule {
    pub module: String,
    pub parent: String,
    pub cell: String,
    /// `path:line` of the instantiation, when the log's AST dump gives it.
    pub location: Option<String>,
}

impl YosysFailure {
    /// The first `ERROR:` line of the log.
    fn reason(&self) -> Option<&str> {
        self.log
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("ERROR:") || line.contains(": ERROR: "))
    }

    /// The missing-module error, with the instantiation's `file:line` from the AST dump
    /// (RT-ARCH-808 finding 25).
    pub fn missing_module(&self) -> Option<MissingModule> {
        let rest = self.reason()?.strip_prefix("ERROR: Module `\\")?;
        let (module, tail) = rest.split_once('\'')?;
        let tail = tail.strip_suffix(" is not part of the design.")?;
        let tail = tail.strip_prefix(" referenced in module `\\")?;
        let (parent, tail) = tail.split_once('\'')?;
        let cell = tail
            .strip_prefix(" in cell `\\")?
            .strip_suffix('\'')?
            .to_owned();
        let (module, parent) = (module.to_owned(), parent.to_owned());
        let in_parent = |line: &str| {
            line.contains("AST_MODULE")
                && (line.contains(&format!("str='$abstract\\{parent}'"))
                    || line.contains(&format!("str='\\{parent}'")))
        };
        let wanted = format!("str='\\{cell}'");
        let mut inside = false;
        let mut location = None;
        for line in self.log.lines() {
            if line.contains("AST_MODULE") {
                inside = in_parent(line);
            } else if inside && line.contains("AST_CELL </") && line.contains(&wanted) {
                let span = line
                    .split_once('<')
                    .and_then(|(_, rest)| rest.split_once('>'));
                location = span.and_then(|(span, _)| {
                    let (path, position) = span.rsplit_once(':')?;
                    let line = position.split('.').next()?;
                    Some(format!("{path}:{line}"))
                });
                break;
            }
        }
        Some(MissingModule {
            module,
            parent,
            cell,
            location,
        })
    }
}

impl std::fmt::Display for YosysFailure {
    /// A missing module prints its one meaningful line and a pointer to the library listing;
    /// the full log stays on the error for `-v` (RT-ARCH-808 finding 25). Any other failure
    /// leads with the first `ERROR:` line so the first line of a rendered error names the
    /// reason (RT-ARCH-771); the complete log follows.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A library guard (`rt_error_*`) is an undefined module on purpose: its resolution
        // path and diagnostics read the log lines, so it keeps the full form.
        if let Some(missing) = self
            .missing_module()
            .filter(|missing| !missing.module.starts_with("rt_error_"))
        {
            let place = missing
                .location
                .as_ref()
                .map_or(String::new(), |location| format!(", {location}"));
            return write!(
                f,
                "Yosys {} failed: module `{}` is not defined (instantiated as `{}` in module `{}`{place}): it is in neither the sources nor a library_dirs directory. `computwin library list` lists the bundled library modules with their ports and parameters; -v prints the full Yosys log",
                self.label, missing.module, missing.cell, missing.parent
            );
        }
        write!(f, "Yosys {} failed", self.label)?;
        if let Some(reason) = self.reason() {
            write!(f, ": {reason}")?;
        }
        write!(f, ":\n{}", self.log)
    }
}
impl std::error::Error for YosysFailure {}

/// An authored HDL source the frontend rejected while parsing, located by its
/// project-relative path (RT-ARCH-337 form), captured digest and line. Parsing
/// depends only on sources, includes and defines, never on a parameter
/// candidate, so this is an input defect that stops before candidate search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceDiagnostic {
    pub path: String,
    pub sha256: String,
    pub line: u32,
    pub message: String,
}
impl std::fmt::Display for SourceDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.path, self.line, self.message)
    }
}
impl std::error::Error for SourceDiagnostic {}

/// The first `<path>:<line>: ERROR: <message>` of a failed parse, when it
/// names a declared authored source; otherwise the failure is returned as is.
fn locate_parse_failure(
    error: anyhow::Error,
    project: &Project,
    aliases: &[(String, PathBuf)],
    workspace: &Path,
    source_snapshots: &[crate::project::InputDigest],
) -> anyhow::Error {
    let Some(failure) = error.downcast_ref::<YosysFailure>() else {
        return error;
    };
    let located = failure.log.lines().find_map(|line| {
        let (location, message) = line.split_once(": ERROR: ")?;
        let (path, number) = location.rsplit_once(':')?;
        let line = number.parse::<u32>().ok().filter(|line| *line > 0)?;
        let reported = Path::new(path);
        // Select the exact staging alias before rewriting the display path:
        // overlapping declared roots can contain different captured bytes.
        let staged = aliases.iter().find_map(|(alias, root)| {
            let relative = reported
                .strip_prefix(alias)
                .or_else(|_| reported.strip_prefix(workspace.join(alias)))
                .ok()?;
            if !relative
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
            {
                return None;
            }
            Some((root.join(relative), workspace.join(alias).join(relative)))
        });
        let (path, expected) = if let Some((original, staged)) = staged {
            (original, digest(&staged).ok()?)
        } else {
            // Direct source diagnostics bind only the pre-parse source snapshot,
            // even when that source also lies beneath an include root.
            let expected = source_snapshots
                .iter()
                .find(|input| input.path == reported)?
                .clone();
            (reported.to_path_buf(), expected)
        };
        if !project.allows_source(&path) {
            return None;
        }
        match digest(&path) {
            Ok(current) if current.sha256 == expected.sha256 => Some(Ok(SourceDiagnostic {
                path: crate::project::project_relative(&project.root, &path)?,
                sha256: expected.sha256,
                line,
                message: message.trim().to_owned(),
            })),
            _ => Some(Err(anyhow::anyhow!(
                "source changed during parse: {}",
                path.display()
            ))),
        }
    });
    match located {
        Some(Ok(diagnostic)) => diagnostic.into(),
        Some(Err(drift)) => drift,
        None => error,
    }
}

/// A parse-time rejection located like [`locate_parse_failure`] does for a Yosys log line.
pub(crate) fn source_diagnostic(
    project: &Project,
    ordered: &[PathBuf],
    path: &str,
    line: u32,
    message: &str,
) -> anyhow::Error {
    // The reader names a file by its real path; the project names it as authored (on macOS
    // `/var` and `/private/var` are one file). Locate by file identity, report the authored path.
    let real = Path::new(path).canonicalize().ok();
    let path = ordered
        .iter()
        .find(|p| real.is_some() && p.canonicalize().ok() == real)
        .map_or_else(|| path.to_owned(), |p| p.display().to_string());
    let failure = YosysFailure {
        label: "parse".into(),
        log: format!("{path}:{line}: ERROR: {message}\n"),
    };
    let snapshots: Vec<_> = ordered
        .iter()
        .filter_map(|p| crate::project::project_digest(&project.root, p).ok())
        .collect();
    locate_parse_failure(failure.into(), project, &[], Path::new(""), &snapshots)
}

/// Resource limits apply even when source generation does not terminate.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Hang watchdog only; expiry never rejects a design. It watches the Yosys child process and,
    /// on the native front end (an in-process run that cannot be interrupted), the elapsed time of
    /// the reader, which is reported when it ran past the limit; zero grants no runtime.
    pub timeout: Duration,
    /// Bound on the block tree: cells summed over all derived module types. It is the work done
    /// before any expansion. Default 2,000,000: the full 2GW design has 35 types and tens of
    /// thousands of cells, so this admits it with about two orders of magnitude to spare, and a
    /// tree of this size (a few hundred bytes per cell) stays under about 1 GB. The yosys output
    /// budget (`max_output_bytes`) already caps how many cells a Yosys netlist can hold; the
    /// native front end writes no netlist, so this bound and `max_expansion` are its budgets.
    pub max_unique_work: usize,
    /// Bound on the flat instance list [`crate::block_tree::BlockTree::expand`] produces.
    pub max_expansion: usize,
    /// Size of the Yosys working directory (sources, logs and netlist). The native front end has
    /// no such output, so only the Yosys path (fallback or forced) applies it.
    pub max_output_bytes: u64,
    pub max_depth: usize,
}
thread_local! {
    static EXPANSION_BUDGET: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Select a fixture limit for the independent flat oracle on this thread.
pub fn with_expansion_budget<R>(budget: usize, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<usize>);
    impl Drop for Restore {
        fn drop(&mut self) {
            EXPANSION_BUDGET.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(EXPANSION_BUDGET.with(|cell| cell.replace(Some(budget))));
    f()
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            timeout: crate::watchdog::DEFAULT_WATCHDOG,
            max_unique_work: 2_000_000,
            max_expansion: EXPANSION_BUDGET
                .with(|cell| cell.get())
                .unwrap_or(1_000_000),
            max_output_bytes: 256 * 1024 * 1024,
            max_depth: 256,
        }
    }
}
/// The elaborator toolchain cannot be used: a typed environment failure, not
/// a design error and never an infeasibility verdict (RT-ARCH-771). It has no
/// source, so it is the root cause of any chain that carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolchainError {
    /// The executable ran but did not report the pinned version.
    Unsupported {
        executable: PathBuf,
        found: String,
        required: String,
    },
    /// The executable could not be started.
    Unavailable {
        executable: PathBuf,
        kind: std::io::ErrorKind,
        message: String,
    },
    UnsupportedTcl {
        executable: PathBuf,
        found: String,
    },
    UnavailableTcl {
        executable: PathBuf,
        kind: std::io::ErrorKind,
        message: String,
    },
}
/// Where the pinned-toolchain install script is, for the remedy text: its full path when the
/// bundled tree (`COMPUTWIN_SHARE`, the package's `share/computwin` or the build checkout) holds
/// it, otherwise the statement that it ships in the source repository only.
fn install_script_remedy() -> String {
    install_script_remedy_in(crate::project::bundled_root().ok())
}

fn install_script_remedy_in(root: Option<PathBuf>) -> String {
    let script = root
        .map(|root| root.join("tools/verilog/install.py"))
        .filter(|path| path.is_file());
    match script {
        Some(script) => format!(
            "install it with `python3.12 {} --output DIR` and put DIR/bin on PATH (see {})",
            script.display(),
            script.with_file_name("README.md").display()
        ),
        None => "the install script tools/verilog/install.py ships in the source repository, \
                 not with this binary; with a binary only, obtain the pinned build elsewhere"
            .to_owned(),
    }
}

/// The pinned version as one balanced string, `Yosys 0.70 (git sha1 28ba3cb92)`. The admission
/// constant is a match prefix ending in a comma.
fn required_version() -> String {
    format!("{})", YOSYS_VERSION.trim_end_matches(','))
}

/// The remedy for a missing or non-pinned elaborator, for binary-only users as well: the exact
/// required version, the `COMPUTWIN_YOSYS` override and the install script where it exists.
pub fn toolchain_remedy() -> String {
    format!(
        "computwin needs exactly {} (a different version is refused); put that yosys on PATH or \
         set COMPUTWIN_YOSYS to its path; {}",
        required_version(),
        install_script_remedy()
    )
}

fn tcl_remedy() -> String {
    format!(
        "computwin needs Tcl 9.0.4 beside the pinned Yosys; put it on PATH with the pinned \
         toolchain, or use the bundled computwin launcher; {}",
        install_script_remedy()
    )
}
impl std::fmt::Display for ToolchainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedTcl { executable, found } => write!(
                f,
                "unsupported Tcl runtime {found} at {}; required Tcl 9.0.4; {}",
                executable.display(),
                tcl_remedy()
            ),
            Self::UnavailableTcl {
                executable,
                message,
                ..
            } => write!(
                f,
                "cannot start Tcl interpreter at {}: {message}; {}",
                executable.display(),
                tcl_remedy()
            ),
            Self::Unsupported {
                executable,
                found,
                required,
            } => write!(
                f,
                "unsupported elaborator version {found} at {}; required {required}; \
                 {}",
                executable.display(),
                toolchain_remedy()
            ),
            Self::Unavailable {
                executable,
                message,
                ..
            } => write!(
                f,
                "cannot start elaborator at {} (set COMPUTWIN_YOSYS): {message}; \
                 {}",
                executable.display(),
                toolchain_remedy()
            ),
        }
    }
}
impl std::error::Error for ToolchainError {}

/// Which front end builds the elaborated modules. The native reader (RT-ARCH-814 step 2) is the
/// default and falls back to Yosys, as a whole design, for a design outside its subset. Yosys is
/// the reference oracle and the fallback; `COMPUTWIN_FRONTEND=yosys` forces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frontend {
    Yosys,
    Native,
}
impl Frontend {
    /// Native unless `COMPUTWIN_FRONTEND=yosys`.
    pub fn from_env() -> Self {
        match std::env::var("COMPUTWIN_FRONTEND").as_deref() {
            Ok("yosys") => Frontend::Yosys,
            _ => Frontend::Native,
        }
    }
}

/// Which front end produced one elaboration, and why Yosys did when the native reader was
/// wanted. `fallback` is the construct and module that put the design outside the native subset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontendReport {
    pub used: Frontend,
    pub fallback: Option<String>,
}
impl FrontendReport {
    fn announce(&self) {
        let line = match (&self.used, &self.fallback) {
            (Frontend::Native, _) => "native".to_owned(),
            (Frontend::Yosys, Some(reason)) => format!("yosys (fallback: {reason})"),
            (Frontend::Yosys, None) => "yosys (forced by COMPUTWIN_FRONTEND=yosys)".to_owned(),
        };
        tracing::info!("elaboration front end: {line}");
        fabric_model::stage_timing::mark(&format!("front_end {line}"));
    }
}

#[derive(Debug, Clone)]
pub struct Elaborator {
    pub executable: PathBuf,
    /// Optional leading arguments prepended before Yosys flags (e.g. `["__yosys"]` for self-launch).
    pub prefix_args: Vec<String>,
    pub limits: Limits,
    pub frontend: Frontend,
    /// Leave the copies of a generate index (`genblk1[3].i`, a `localparam`-marked constant net)
    /// out of the modules the native reader writes (RT-ARCH-814 4b.3e). Yosys writes them as nets,
    /// so the modules equal Yosys's only with this off, the default; the term track sets it on.
    /// Every reader skips a net marked `parameter` or `localparam` (`is_parameter_net`, the
    /// selector inventory), so nothing it reads differs. It has no effect on the Yosys path.
    pub omit_index_copies: bool,
    /// The first executable admitted by [`Elaborator::probe`] and its exact
    /// version line, set once. A clone made after a probe keeps it, so a
    /// search that clones one probed elaborator per candidate probes once.
    /// After `executable` changes, every probe runs `-V` again; the cache
    /// never answers for an executable it did not probe.
    probed: std::sync::OnceLock<(PathBuf, Vec<String>, String)>,
}
impl Default for Elaborator {
    fn default() -> Self {
        if let Some(explicit) = std::env::var_os("COMPUTWIN_YOSYS") {
            return Self::new(PathBuf::from(explicit));
        }
        if SELF_LAUNCH_YOSYS.load(Ordering::Acquire) {
            if let Ok(exe) = std::env::current_exe() {
                let mut elab = Self::new(exe);
                elab.prefix_args = vec!["__yosys".into()];
                return elab;
            }
        }
        Self::new(PathBuf::from("yosys"))
    }
}
impl Elaborator {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            prefix_args: Vec::new(),
            limits: Limits::default(),
            frontend: Frontend::from_env(),
            omit_index_copies: false,
            probed: std::sync::OnceLock::new(),
        }
    }

    /// Run `-V` and admit only the pinned build identity. Only the first
    /// admitted executable is cached; any other `executable` is probed on
    /// every call. Fails with [`ToolchainError`] for a missing or non-pinned
    /// Yosys.
    pub fn probe(&self) -> Result<String> {
        if let Some((executable, prefix, version)) = self.probed.get() {
            if *executable == self.executable && *prefix == self.prefix_args {
                return Ok(version.clone());
            }
        }
        let temp = tempfile::tempdir().context("create elaborator probe workspace")?;
        let version_output = self.run(temp.path(), &["-V".into()], "version")?;
        // Persist the native build identity exactly; unexpected launcher output
        // is not part of an admitted version.
        let version_lines: Vec<_> = version_output
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        if version_lines.len() != 1 || !is_supported_yosys_version(version_lines[0]) {
            bail!(ToolchainError::Unsupported {
                executable: self.executable.clone(),
                found: version_output.trim().to_owned(),
                // The admission constant is a match prefix ending in a comma.
                required: required_version(),
            });
        }
        let version = version_lines[0].to_owned();
        let _ = self.probed.set((
            self.executable.clone(),
            self.prefix_args.clone(),
            version.clone(),
        ));
        Ok(version)
    }

    /// Elaborate a concrete assignment. Every declared domain must already be chosen.
    pub fn elaborate(
        &self,
        project: &Project,
        choices: &BTreeMap<String, ParameterValue>,
    ) -> Result<ElaboratedDesign> {
        self.elaborate_reporting(project, choices)
            .map(|(design, _)| design)
    }

    /// [`Elaborator::elaborate`], also naming the front end that produced the result.
    pub fn elaborate_reporting(
        &self,
        project: &Project,
        choices: &BTreeMap<String, ParameterValue>,
    ) -> Result<(ElaboratedDesign, FrontendReport)> {
        let (blocks, report) = self.elaborate_blocks_reporting_unchecked(project, choices)?;
        Ok((blocks.expand(self.limits.max_expansion)?, report))
    }

    /// Elaborate a concrete assignment up to the block tree: the module types, the tree of their
    /// cells and the net classes per type, with no flat instance list (RT-ARCH-814 step 4b).
    /// [`BlockDesign::expand`] adds the flat list and the flat identity check, so
    /// [`Elaborator::elaborate_reporting`] is this plus that and nothing else. A design whose
    /// identities cannot be proven distinct from the tree alone is refused here: it needs the flat
    /// check.
    pub fn elaborate_blocks(
        &self,
        project: &Project,
        choices: &BTreeMap<String, ParameterValue>,
    ) -> Result<BlockDesign> {
        self.elaborate_blocks_reporting(project, choices)
            .map(|(design, _)| design)
    }

    /// [`Elaborator::elaborate_blocks`], also naming the front end that produced the result.
    pub fn elaborate_blocks_reporting(
        &self,
        project: &Project,
        choices: &BTreeMap<String, ParameterValue>,
    ) -> Result<(BlockDesign, FrontendReport)> {
        let (design, report) = self.elaborate_blocks_reporting_unchecked(project, choices)?;
        require_distinct_identities(&design.tree)?;
        Ok((design, report))
    }

    fn elaborate_blocks_reporting_unchecked(
        &self,
        project: &Project,
        choices: &BTreeMap<String, ParameterValue>,
    ) -> Result<(BlockDesign, FrontendReport)> {
        project.verify_configuration()?;
        let parameters = resolve_parameters(project, choices)?;
        let ordered = ordered_sources(project)?;
        let mut fallback = None;
        if self.frontend == Frontend::Native {
            match self.elaborate_native_inner(project, &parameters, &ordered)? {
                Ok(design) => {
                    let report = FrontendReport {
                        used: Frontend::Native,
                        fallback: None,
                    };
                    return Ok((design, report));
                }
                Err(reason) => fallback = Some(reason),
            }
        }
        let report = FrontendReport {
            used: Frontend::Yosys,
            fallback,
        };
        report.announce();
        let design = self.elaborate_yosys(project, &parameters, &ordered)?;
        Ok((design, report))
    }

    /// The Yosys path: the reference oracle and the fallback.
    fn elaborate_yosys(
        &self,
        project: &Project,
        parameters: &BTreeMap<String, ParameterValue>,
        ordered: &[PathBuf],
    ) -> Result<BlockDesign> {
        let parameters = parameters.clone();
        let temp = tempfile::tempdir().context("create elaboration workspace")?;
        let version = self.probe()?;
        let mut aliases = Vec::new();
        for (index, root) in project.include_roots.iter().enumerate() {
            let name = format!("__computwin_include_{index}");
            copy_include_root(root, &temp.path().join(&name), self.limits.max_output_bytes)?;
            aliases.push((name, root.clone()));
        }
        let macro_source = project
            .manifest
            .defines
            .iter()
            .map(|(name, value)| format!("`define {name} {value}\n"))
            .collect::<String>();
        fs::write(temp.path().join("__computwin_macros.vh"), macro_source)?;
        let read = read_script(ordered, &aliases)?;
        fs::write(temp.path().join("parse.ys"), &read)?;
        let source_snapshots = ordered
            .iter()
            .map(|path| crate::project::project_digest(&project.root, path))
            .collect::<Result<Vec<_>>>()?;
        let parsed = self
            .run(
                temp.path(),
                &[
                    "-Q".into(),
                    "-T".into(),
                    "-E".into(),
                    "parse.d".into(),
                    "-s".into(),
                    "parse.ys".into(),
                ],
                "parse",
            )
            .map_err(|error| {
                locate_parse_failure(error, project, &aliases, temp.path(), &source_snapshots)
            })?;
        fabric_model::stage_timing::mark("yosys_parse");
        let normalized = normalize_paths(&parsed, &aliases);
        let declarations = parse_declarations(&normalized)?;
        validate_preprocessed(&normalized)?;
        let top = declarations
            .get(&project.manifest.top)
            .context("explicit top is not a declared module")?;
        for name in parameters.keys() {
            ensure!(top.parameters.contains(name), "top has no parameter {name}");
        }
        let mut files = project.supporting_inputs()?;
        for path in dependency_inputs(&temp.path().join("parse.d"))? {
            let path = if path.is_absolute() {
                path
            } else {
                temp.path().join(path)
            }
            .canonicalize()?;
            if path == temp.path().join("parse.ys").canonicalize()?
                || path == temp.path().join("__computwin_macros.vh").canonicalize()?
            {
                continue;
            }
            let original = original_dependency(&path, temp.path(), &aliases)?;
            ensure!(
                project.allows_source(&original),
                "HDL read undeclared source root: {}",
                original.display()
            );
            ensure!(
                digest(&path)?.sha256 == digest(&original)?.sha256,
                "include input changed while staging {}",
                original.display()
            );
            files.push(original);
        }
        files.sort();
        files.dedup();
        let inputs = files
            .iter()
            .map(|path| crate::project::project_digest(&project.root, path))
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            digest(&project.manifest_path)?.sha256 == project.manifest_sha256,
            "project manifest changed after loading"
        );
        let mut script = read;
        if !parameters.is_empty() {
            if top.blackbox {
                // chparam deliberately skips boxed modules. Temporarily expose
                // only the selected top, then restore its authored leaf marker.
                script.push_str(&format!(
                    "setattr -mod -unset blackbox =$abstract\\{}\n",
                    project.manifest.top
                ));
            }
            // chparam handles string constants correctly; hierarchy -chparam in
            // the pinned Yosys version does not. Both act before hierarchy checks.
            script.push_str("chparam");
            for (name, value) in &parameters {
                script.push_str(&format!(" -set {name} {}", hdl_parameter(value)));
            }
            script.push_str(&format!(" =$abstract\\{}\n", project.manifest.top));
        }
        script.push_str(&format!(
            "hierarchy -check -keep_portwidths -top {}\n",
            project.manifest.top
        ));
        if top.blackbox && !parameters.is_empty() {
            script.push_str(&format!(
                "setattr -mod -set blackbox 1 {}\n",
                project.manifest.top
            ));
        }
        script.push_str("write_json elaborated.json\n");
        fs::write(temp.path().join("elaborate.ys"), script)?;
        let elaboration_log = self.run(
            temp.path(),
            &[
                "-Q".into(),
                "-T".into(),
                "-E".into(),
                "elaborate.d".into(),
                "-s".into(),
                "elaborate.ys".into(),
            ],
            "elaborate",
        )?;
        fabric_model::stage_timing::mark("yosys_elaborate");
        let elaboration_log = normalize_paths(&elaboration_log, &aliases);
        let declarations = parse_declarations(&elaboration_log)?;
        validate_preprocessed(&elaboration_log)?;
        for input in &inputs {
            ensure!(
                digest(&input.path)? == *input,
                "input changed during elaboration: {}",
                input.path.display()
            );
        }
        let mut second = dependency_inputs(&temp.path().join("elaborate.d"))?
            .into_iter()
            .map(|p| {
                if p.is_absolute() {
                    p.canonicalize()
                } else {
                    temp.path().join(p).canonicalize()
                }
            })
            .collect::<std::io::Result<Vec<_>>>()?;
        second.retain(|p| {
            p != &temp.path().join("elaborate.ys").canonicalize().unwrap()
                && p != &temp
                    .path()
                    .join("__computwin_macros.vh")
                    .canonicalize()
                    .unwrap()
        });
        second = second
            .iter()
            .map(|p| original_dependency(p, temp.path(), &aliases))
            .collect::<Result<Vec<_>>>()?;
        second.sort();
        second.dedup();
        ensure!(
            second.iter().all(|p| files.contains(p)),
            "elaboration read an input absent from the parsed source receipt"
        );
        #[derive(Deserialize)]
        struct Netlist {
            modules: BTreeMap<String, Module>,
        }
        let mut netlist: Netlist = serde_json::from_str(&normalize_paths(
            &fs::read_to_string(temp.path().join("elaborated.json"))?,
            &aliases,
        ))?;
        fabric_model::stage_timing::mark(&format!(
            "netlist_json_parsed modules={}",
            netlist.modules.len()
        ));
        netlist
            .modules
            .retain(|name, _| !name.starts_with("$abstract\\"));
        decode_parameters(&mut netlist.modules)?;
        validate_modules(&netlist.modules)?;
        let tree = BlockTree::build(
            &project.manifest.top,
            &netlist.modules,
            &declarations,
            self.limits.max_unique_work,
            self.limits.max_depth,
        )?;
        tree.report();
        let nets = crate::net_classes::NetClasses::build(&project.manifest.top, &netlist.modules)?;
        nets.report();
        Ok(BlockDesign {
            top: project.manifest.top.clone(),
            modules: netlist.modules,
            declarations,
            tree,
            nets,
            terms: None,
            evidence: Evidence {
                profile: PROFILE.into(),
                tool_version: version.trim().into(),
                inputs,
                parameters,
            },
        })
    }

    /// Elaborate with the native front end only. `Ok(Err(reason))` means the design is outside the
    /// native subset and the Yosys path would be taken.
    pub fn elaborate_native_only(
        &self,
        project: &Project,
        choices: &BTreeMap<String, ParameterValue>,
    ) -> Result<std::result::Result<ElaboratedDesign, String>> {
        project.verify_configuration()?;
        let parameters = resolve_parameters(project, choices)?;
        let ordered = ordered_sources(project)?;
        match self.elaborate_native_inner(project, &parameters, &ordered)? {
            Ok(blocks) => Ok(Ok(blocks.expand(self.limits.max_expansion)?)),
            Err(reason) => Ok(Err(reason)),
        }
    }

    fn elaborate_native_inner(
        &self,
        project: &Project,
        parameters: &BTreeMap<String, ParameterValue>,
        ordered: &[PathBuf],
    ) -> Result<std::result::Result<BlockDesign, String>> {
        use crate::native::{canonical_bits, elaborate as native_elaborate, Input, Outcome};
        let input = Input {
            project,
            parameters,
            sources: ordered,
            include_dirs: project
                .include_roots
                .iter()
                .map(|root| (root.clone(), root.clone()))
                .collect(),
            max_depth: self.limits.max_depth,
            omit_index_copies: self.omit_index_copies,
        };
        // A caller granting no runtime gets the watchdog before any work, as on the Yosys path.
        if self.limits.timeout.is_zero() {
            bail!(crate::watchdog::WatchdogExpired {
                stage: "elaboration during native front end".into(),
                elapsed: Duration::ZERO,
                configured: self.limits.timeout,
            });
        }
        let started = Instant::now();
        let outcome = native_elaborate(&input);
        // The reader runs in this process and cannot be interrupted; a run that took longer than
        // the watchdog is still reported as one (an environment failure, never a design verdict).
        let elapsed = started.elapsed();
        if elapsed > self.limits.timeout {
            bail!(crate::watchdog::WatchdogExpired {
                stage: "elaboration during native front end".into(),
                elapsed,
                configured: self.limits.timeout,
            });
        }
        let mut native = match outcome {
            Outcome::Done(native) => native,
            Outcome::Fallback(reason) => return Ok(Err(reason)),
            Outcome::Failed(error) => return Err(error),
        };
        // Announced as soon as the reader accepts the design, so a later budget stop still
        // says which front end ran.
        FrontendReport {
            used: Frontend::Native,
            fallback: None,
        }
        .announce();
        fabric_model::stage_timing::mark(&format!(
            "native_frontend modules={} terms={}",
            native.modules.len(),
            native.terms.len()
        ));
        canonical_bits(&mut native.modules);
        fabric_model::stage_timing::mark("native_canonical_bits");
        decode_parameters(&mut native.modules)?;
        validate_modules(&native.modules)?;
        fabric_model::stage_timing::mark("native_decode_validate");
        let mut files = project.supporting_inputs()?;
        for path in &native.read_files {
            // The dependency receipt, as `parse.d` is for Yosys: every file read is a declared
            // source, include or library root.
            let path = path.canonicalize()?;
            ensure!(
                project.allows_source(&path),
                "HDL read undeclared source root: {}",
                path.display()
            );
            files.push(path);
        }
        files.sort();
        files.dedup();
        let inputs = files
            .iter()
            .map(|path| crate::project::project_digest(&project.root, path))
            .collect::<Result<Vec<_>>>()?;
        let tree = BlockTree::build(
            &project.manifest.top,
            &native.modules,
            &native.declarations,
            self.limits.max_unique_work,
            self.limits.max_depth,
        )?;
        tree.report();
        let nets = crate::net_classes::NetClasses::build(&project.manifest.top, &native.modules)?;
        nets.report();
        let terms = native.term_design(&project.manifest.top);
        crate::aspects::report_stage_timing(project, &native.modules, &terms);
        let terms = fabric_design::ir::Attachment::new(terms);
        Ok(Ok(BlockDesign {
            terms: Some(terms),
            top: project.manifest.top.clone(),
            modules: native.modules,
            declarations: native.declarations,
            tree,
            nets,
            evidence: Evidence {
                profile: PROFILE.into(),
                tool_version: NATIVE_TOOL_VERSION.into(),
                inputs,
                parameters: parameters.clone(),
            },
        }))
    }

    fn run(&self, directory: &Path, args: &[String], label: &str) -> Result<String> {
        // A caller granting no runtime must not race a fast child's completion.
        if self.limits.timeout.is_zero() {
            bail!(crate::watchdog::WatchdogExpired {
                stage: format!("elaboration during {label}"),
                elapsed: Duration::ZERO,
                configured: self.limits.timeout,
            });
        }
        let log_path = directory.join(format!("{label}.log"));
        let log = File::create(&log_path)?;
        let mut child = Command::new(&self.executable)
            .args(&self.prefix_args)
            .args(args)
            .current_dir(directory)
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .spawn()
            .map_err(|error| ToolchainError::Unavailable {
                executable: self.executable.clone(),
                kind: error.kind(),
                message: error.to_string(),
            })?;
        let start = Instant::now();
        let status = loop {
            let status = child.try_wait()?;
            // Check completed output too: scheduler timing must not bypass this limit.
            let output_bytes = fs::read_dir(directory)?
                .filter_map(|e| e.ok())
                .filter_map(|e| e.metadata().ok())
                .map(|m| m.len())
                .sum::<u64>();
            if output_bytes > self.limits.max_output_bytes {
                let _ = child.kill();
                let _ = child.wait();
                bail!(ElaborationBudgetExceeded(format!(
                    "elaboration budget exceeded during {label} (output size)"
                )));
            }
            if let Some(status) = status {
                break status;
            }
            let elapsed = start.elapsed();
            if elapsed > self.limits.timeout {
                let _ = child.kill();
                let _ = child.wait();
                bail!(crate::watchdog::WatchdogExpired {
                    stage: format!("elaboration during {label}"),
                    elapsed,
                    configured: self.limits.timeout,
                });
            }
            thread::sleep(Duration::from_millis(10));
        };
        let log = fs::read_to_string(log_path)?;
        if !status.success() {
            bail!(YosysFailure {
                label: label.into(),
                log
            });
        }
        Ok(log)
    }
}

/// The manifest's parameters with the caller's concrete choices applied and checked.
fn resolve_parameters(
    project: &Project,
    choices: &BTreeMap<String, ParameterValue>,
) -> Result<BTreeMap<String, ParameterValue>> {
    let mut parameters = project.manifest.parameters.clone();
    for (name, value) in choices {
        let domain = project
            .manifest
            .parameter_domains
            .get(name)
            .with_context(|| format!("parameter choice {name} is not an authored domain"))?;
        ensure!(
            domain.contains(value),
            "parameter {name} choice is outside its authored domain"
        );
        parameters.insert(name.clone(), value.clone());
    }
    for name in project.manifest.parameter_domains.keys() {
        ensure!(
            choices.contains_key(name),
            "parameter domain {name} requires a concrete choice before elaboration"
        );
    }
    Ok(parameters)
}

/// The sources Yosys reads, in order: the authored ones, then the library modules sorted.
pub fn ordered_sources(project: &Project) -> Result<Vec<PathBuf>> {
    let mut sources = project.source_files.clone();
    for root in &project.library_roots {
        collect_library(root, &mut sources)?;
    }
    sources.sort();
    sources.dedup();
    // Preserve authored source ordering, then deterministically append library declarations.
    let mut ordered = project.source_files.clone();
    for source in sources {
        if !ordered.contains(&source) {
            ordered.push(source);
        }
    }
    Ok(ordered)
}

fn collect_library(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut paths = fs::read_dir(root)?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.sort();
    for path in paths {
        let meta = fs::symlink_metadata(&path)?;
        ensure!(
            !meta.file_type().is_symlink(),
            "library symlinks require an explicitly declared resolved root: {}",
            path.display()
        );
        if meta.is_dir() {
            collect_library(&path, out)?;
        } else if path.extension().is_some_and(|s| s == "v") {
            out.push(path.canonicalize()?);
        }
    }
    Ok(())
}
fn quote(value: &str) -> Result<String> {
    ensure!(
        !value.contains(['\n', '\r', '\0']),
        "unsupported control character in tool argument"
    );
    Ok(format!(
        "\"{}\"",
        value.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}
fn hdl_parameter(value: &ParameterValue) -> String {
    match value {
        // Yosys chparam does not accept a bare negative decimal token. A
        // signed, sized two's-complement literal preserves the entire i64
        // domain without negating i64::MIN or changing string handling.
        ParameterValue::Integer(n) if *n < 0 => format!("64'sh{:016x}", *n as u64),
        ParameterValue::Integer(n) => n.to_string(),
        ParameterValue::String(s) => {
            format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
        }
    }
}
fn read_script(sources: &[PathBuf], aliases: &[(String, PathBuf)]) -> Result<String> {
    let mut script = String::from("read_verilog -defer __computwin_macros.vh\n");
    for source in sources {
        script.push_str(
            "read_verilog -defer -pwires -noblackbox -nosynthesis -dump_ast1 -no_dump_ptr -ppdump",
        );
        for (alias, _) in aliases {
            script.push_str(&format!(" -I{alias}"));
        }
        script.push_str(&format!(" {}\n", quote(&source.to_string_lossy())?));
    }
    Ok(script)
}
fn normalize_paths(text: &str, aliases: &[(String, PathBuf)]) -> String {
    let mut result = text.to_owned();
    for (alias, original) in aliases {
        result = result.replace(&format!("{alias}/"), &format!("{}/", original.display()));
    }
    result
}

fn dependency_inputs(path: &Path) -> Result<Vec<PathBuf>> {
    let text = fs::read_to_string(path)?;
    let (_, rhs) = text
        .split_once(": ")
        .or_else(|| text.split_once(':'))
        .context("invalid Yosys dependency receipt")?;
    let mut words = Vec::new();
    let mut word = String::new();
    let mut escape = false;
    for c in rhs.chars() {
        if escape {
            if c != '\n' {
                word.push(c);
            }
            escape = false;
        } else if c == '\\' {
            escape = true;
        } else if c.is_whitespace() {
            if !word.is_empty() {
                words.push(PathBuf::from(std::mem::take(&mut word)));
            }
        } else {
            word.push(c);
        }
    }
    if !word.is_empty() {
        words.push(PathBuf::from(word));
    }
    Ok(words)
}

fn ast_name(line: &str) -> Option<String> {
    let tail = line.split_once(" str='")?.1;
    let end = tail.rfind('\'')?;
    Some(
        tail[..end]
            .strip_prefix('\\')
            .unwrap_or(&tail[..end])
            .to_owned(),
    )
}
fn ast_source(line: &str) -> Result<String> {
    Ok(line
        .split_once('<')
        .and_then(|(_, s)| s.split_once('>'))
        .context("missing AST source location")?
        .0
        .to_owned())
}
fn parse_declarations(log: &str) -> Result<BTreeMap<String, ModuleDeclaration>> {
    let mut declarations = BTreeMap::new();
    let mut current: Option<ModuleDeclaration> = None;
    let mut stack: Vec<(usize, String, Option<GenerateDeclaration>)> = Vec::new();
    let mut blackbox_attribute = false;
    // RT-ARCH-120: an unknown `rt_*` attribute is reported at its authored
    // value, the AST node that immediately follows its `ATTR` line.
    let mut unknown_attribute: Option<String> = None;
    for line in log.lines() {
        let text = line.trim_start();
        if let Some(attribute) = text.strip_prefix("ATTR \\") {
            let attribute = attribute.trim_end_matches(':');
            blackbox_attribute = attribute == "blackbox"
                && stack.first().is_some_and(|(indent, kind, _)| {
                    kind == "AST_MODULE" && line.len() - text.len() == indent + 2
                });
            if attribute.starts_with("rt_") && attribute != "rt_spec" {
                unknown_attribute = Some(attribute.to_owned());
            }
        }
        if !text.starts_with("AST_") {
            continue;
        }
        if let Some(attribute) = unknown_attribute.take() {
            bail!(
                "unknown physical attribute {attribute} in source module {} at {}",
                current
                    .as_ref()
                    .map(|m| m.name.as_str())
                    .unwrap_or("<unknown>"),
                ast_source(text)?
            );
        }
        let indent = line.len() - text.len();
        let kind = text.split_whitespace().next().unwrap();
        if blackbox_attribute {
            if let Some(module) = current.as_mut() {
                module.blackbox = text
                    .split_once(" bits='")
                    .and_then(|(_, tail)| tail.split_once('\''))
                    .is_some_and(|(bits, _)| bits.contains('1'));
            }
            blackbox_attribute = false;
        }
        while stack.last().is_some_and(|(n, _, _)| *n >= indent) {
            stack.pop();
        }
        // A blackbox module may be the part's real RTL: its body is left to simulation, and the
        // elaborator keeps its ports and drops the rest. Everywhere else behaviour is rejected.
        let in_blackbox_module = stack
            .first()
            .is_some_and(|(_, kind, _)| kind == "AST_MODULE")
            && current.as_ref().is_some_and(|module| module.blackbox);
        ensure!(
            in_blackbox_module
                || !matches!(
                    kind,
                    "AST_ALWAYS" | "AST_INITIAL" | "AST_MEMORY" | "AST_TASK" | "AST_TCALL"
                ),
            "unsupported behavioral construct {kind} at {}",
            ast_source(text)?
        );
        if kind == "AST_MODULE" {
            if let Some(module) = current.take() {
                insert_declaration(&mut declarations, module)?;
            }
            let name = ast_name(text)
                .context("module declaration has no name")?
                .trim_start_matches("$abstract\\")
                .to_owned();
            current = Some(ModuleDeclaration {
                name,
                blackbox: false,
                source: ast_source(text)?,
                parameters: BTreeSet::new(),
                cells: Vec::new(),
            });
            stack.clear();
        }
        let mut scope = None;
        if kind == "AST_GENBLOCK" {
            scope = Some(GenerateDeclaration {
                name: ast_name(text).unwrap_or_default(),
                indexed: stack
                    .last()
                    .is_some_and(|(_, kind, _)| kind == "AST_GENFOR"),
            });
        }
        if let Some(module) = current.as_mut() {
            if kind == "AST_PARAMETER"
                && stack
                    .last()
                    .is_some_and(|(_, kind, _)| kind == "AST_MODULE")
            {
                module
                    .parameters
                    .insert(ast_name(text).context("parameter has no name")?);
            }
            if kind == "AST_CELL" {
                module.cells.push(CellDeclaration {
                    name: ast_name(text).context("cell has no name")?,
                    source: ast_source(text)?,
                    scopes: stack
                        .iter()
                        .filter_map(|(_, _, scope)| scope.clone())
                        .collect(),
                });
            }
        }
        stack.push((indent, kind.to_owned(), scope));
    }
    ensure!(
        unknown_attribute.is_none(),
        "unknown physical attribute {} has no source location",
        unknown_attribute.unwrap_or_default()
    );
    if let Some(module) = current {
        insert_declaration(&mut declarations, module)?;
    }
    Ok(declarations)
}

/// Reject a second declaration of one module name at both authored locations.
fn insert_declaration(
    declarations: &mut BTreeMap<String, ModuleDeclaration>,
    module: ModuleDeclaration,
) -> Result<()> {
    if let Some(first) = declarations.get(&module.name) {
        bail!(
            "duplicate module declaration {} at {} (first declared at {})",
            module.name,
            module.source,
            first.source
        );
    }
    declarations.insert(module.name.clone(), module);
    Ok(())
}

// Yosys deliberately discards delays. Inspect its real preprocessor output for
// timing syntax before accepting its AST; this is not an HDL syntax parser.
// RT-ARCH-120: each preprocessed line keeps its authored `file:line` from the
// tool's own `file_push`/`file_pop` markers, so a rejection names its source.
fn validate_preprocessed(log: &str) -> Result<()> {
    let mut in_pp = false;
    let mut code = String::new();
    let mut origins: Vec<String> = Vec::new();
    // (file, next authored line) for each open preprocessor input.
    let mut files: Vec<(String, usize)> = Vec::new();
    for line in log.lines() {
        if line.contains("-- Verilog code after preprocessor --") {
            in_pp = true;
            files.clear();
            continue;
        }
        if line.contains("-- END OF DUMP --") {
            in_pp = false;
        }
        if !in_pp {
            continue;
        }
        if let Some(file) = line.strip_prefix("`file_push ") {
            files.push((file.trim().trim_matches('"').to_owned(), 1));
            continue;
        }
        if line.starts_with("`file_pop") {
            files.pop();
            continue;
        }
        let origin = match files.last_mut() {
            Some((file, number)) => {
                let origin = format!("{file}:{number}");
                *number += 1;
                origin
            }
            None => "<preprocessed HDL>".to_owned(),
        };
        code.push_str(line);
        code.push('\n');
        origins.push(origin);
    }
    // Blank comments, strings and escaped identifiers but keep their newlines,
    // so a match offset still identifies its preprocessed line.
    let clean = Regex::new(r#"(?s)/\*.*?\*/|//[^\n]*|"(?:\\.|[^"\\])*"|\\[^\s]+"#)?.replace_all(
        &code,
        |m: &regex::Captures| {
            m[0].chars()
                .map(|c| if c == '\n' { '\n' } else { ' ' })
                .collect::<String>()
        },
    );
    let located = |offset: usize| {
        let index = clean[..offset].matches('\n').count();
        origins
            .get(index)
            .cloned()
            .unwrap_or_else(|| "<preprocessed HDL>".to_owned())
    };
    if let Some(found) = Regex::new(r"\bassign\s*(?:\([^)]*\)\s*)?#")?.find(&clean) {
        bail!(
            "unsupported continuous-assignment delay at {}",
            located(found.start())
        );
    }
    if let Some(found) = Regex::new(r"\bspecify\b|\bspecparam\b")?.find(&clean) {
        bail!(
            "unsupported timing specification at {}",
            located(found.start())
        );
    }
    Ok(())
}

fn validate_attributes(attributes: &BTreeMap<String, Value>, where_: &str) -> Result<()> {
    for name in attributes.keys() {
        ensure!(
            !name.starts_with("rt_") || name == "rt_spec",
            "unknown physical attribute {name} at {where_}"
        );
    }
    if let Some(spec) = attributes.get("rt_spec") {
        ensure!(
            spec.as_str().is_some_and(|s| !s.is_empty()),
            "rt_spec must be a nonempty specification identifier at {where_}"
        );
    }
    Ok(())
}
pub fn validate_modules(modules: &BTreeMap<String, Module>) -> Result<()> {
    for (name, module) in modules {
        let source = module
            .attributes
            .get("src")
            .and_then(Value::as_str)
            .unwrap_or(name);
        validate_attributes(&module.attributes, source)?;
        if module
            .attributes
            .get("blackbox")
            .and_then(Value::as_str)
            .is_some_and(|s| s.contains('1'))
        {
            ensure!(
                module.specification_id().is_some(),
                "unregistered blackbox {name} at {source}: rt_spec is required"
            );
        }
        for (port_name, port) in &module.ports {
            ensure!(
                port.bits
                    .runs()
                    .iter()
                    .all(|r| matches!(r, Run::Wires { .. })),
                "constant on attachment port {name}/{port_name} at {source}"
            );
        }
        for (cell_name, cell) in &module.cells {
            let cell_source = cell
                .attributes
                .get("src")
                .and_then(Value::as_str)
                .unwrap_or(source);
            validate_attributes(&cell.attributes, cell_source)?;
            // RT-ARCH-180: a part is selected only by its module declaration;
            // an instance attribute must not silently select or override it.
            ensure!(
                !cell.attributes.contains_key("rt_spec"),
                "rt_spec is a module attribute; instance {cell_name} cannot select or override a part at {cell_source}"
            );
            ensure!(
                modules.contains_key(&cell.module_type),
                "unsupported logic or unresolved module {} at {cell_source}",
                cell.module_type
            );
            for (port, bits) in &cell.connections {
                let target = modules[&cell.module_type]
                    .ports
                    .get(port)
                    .with_context(|| format!("unknown module port {port} at {cell_source}"))?;
                ensure!(bits.is_empty() || bits.len()==target.bits.len(),"physical attachment width mismatch at {name}/{cell_name}/{port}: {} supplied, {} declared ({cell_source})",bits.len(),target.bits.len());
                ensure!(
                    bits.runs().iter().all(|r| matches!(r, Run::Wires { .. })),
                    "constant on attachment {name}/{cell_name}/{port} at {cell_source}"
                );
            }
        }
        for (net_name, net) in &module.netnames {
            let net_source = net
                .attributes
                .get("src")
                .and_then(Value::as_str)
                .unwrap_or(source);
            validate_attributes(&net.attributes, net_source)?;
            // Port attributes also appear on their corresponding netname.
            // A physical part is selected only by a module declaration.
            ensure!(
                !net.attributes.contains_key("rt_spec"),
                "rt_spec is a module attribute; net {name}/{net_name} cannot select or override a part at {net_source}"
            );
        }
    }
    Ok(())
}
/// RT-ARCH-120: authored instance identity is the typed hierarchy path, and
/// selectors address its canonical spelling. Two instances that share either
/// (for example instance `g` holding `c` beside generate scope `g` holding `c`,
/// both `g/c`) are rejected here, at both authored sources, instead of
/// reaching constraint binding or structural-root admission.
pub(crate) fn reject_colliding_identities(instances: &[Instance]) -> Result<()> {
    let mut typed: BTreeMap<&HierarchyPath, &Instance> = BTreeMap::new();
    let mut spellings: BTreeMap<String, &Instance> = BTreeMap::new();
    for instance in instances {
        if let Some(first) = typed.insert(&instance.path, instance) {
            bail!(
                "duplicate typed instance identity {} at {} and {}",
                instance.path.canonical(),
                first.source,
                instance.source
            );
        }
        if let Some(first) = spellings.insert(instance.path.canonical(), instance) {
            bail!(
                "colliding canonical instance identities {} at {} and {}",
                instance.path.canonical(),
                first.source,
                instance.source
            );
        }
    }
    Ok(())
}

pub fn decode_parameters(modules: &mut BTreeMap<String, Module>) -> Result<()> {
    for (module_name, module) in modules {
        for (name, value) in &module.parameter_default_values {
            let encoded = value
                .as_str()
                .context("non-string Yosys parameter encoding")?;
            let typed = if !encoded.is_empty() && encoded.bytes().all(|b| b == b'0' || b == b'1') {
                let wire = module.netnames.get(name).with_context(|| {
                    format!("missing signed parameter metadata for {module_name}/{name}")
                })?;
                ensure!(
                    encoded.len() <= 64,
                    "parameter {module_name}/{name} exceeds supported 64-bit integer range"
                );
                let raw = u64::from_str_radix(encoded, 2)?;
                let signed = if wire.signed != 0 && encoded.starts_with('1') {
                    if encoded.len() == 64 {
                        raw as i64
                    } else {
                        (raw as i128 - (1i128 << encoded.len())) as i64
                    }
                } else {
                    i64::try_from(raw).context("unsigned parameter exceeds supported i64 range")?
                };
                ParameterValue::Integer(signed)
            } else if encoded.ends_with(' ')
                && encoded
                    .trim_end_matches(' ')
                    .bytes()
                    .all(|b| matches!(b, b'0' | b'1' | b'x' | b'z'))
            {
                ParameterValue::String(encoded[..encoded.len() - 1].to_owned())
            } else if !encoded.is_empty()
                && encoded
                    .bytes()
                    .all(|b| matches!(b, b'0' | b'1' | b'x' | b'z'))
            {
                bail!("parameter {module_name}/{name} has an unknown logic value");
            } else {
                ParameterValue::String(encoded.to_owned())
            };
            module.typed_parameters.insert(name.clone(), typed);
        }
        // Parameter-value observation wires are tool metadata, not physical nets.
        module.netnames.retain(|_, n| {
            !n.attributes
                .get("parameter")
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains('1'))
        });
    }
    Ok(())
}

fn original_dependency(path: &Path, temp: &Path, aliases: &[(String, PathBuf)]) -> Result<PathBuf> {
    for (alias, root) in aliases {
        if let Ok(relative) = path.strip_prefix(temp.join(alias).canonicalize()?) {
            return Ok(root.join(relative).canonicalize()?);
        }
    }
    Ok(path.to_owned())
}
fn copy_include_root(source: &Path, target: &Path, max_bytes: u64) -> Result<()> {
    fn copy(source: &Path, target: &Path, remaining: &mut u64) -> Result<()> {
        fs::create_dir(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let meta = entry.file_type()?;
            ensure!(
                !meta.is_symlink(),
                "include symlinks require explicitly resolved include roots: {}",
                entry.path().display()
            );
            let output = target.join(entry.file_name());
            if meta.is_dir() {
                copy(&entry.path(), &output, remaining)?;
            } else if meta.is_file() {
                let len = entry.metadata()?.len();
                ensure!(len <= *remaining, "include staging byte budget exceeded");
                *remaining -= len;
                fs::copy(entry.path(), output)?;
            }
        }
        Ok(())
    }
    copy(source, target, &mut max_bytes.clone())
}

#[cfg(test)]
mod tests {
    /// RT-ARCH-799: a construct is admitted only inside a module that carries `blackbox`; one
    /// that follows the module, or that stands outside any module, is rejected.
    #[test]
    fn behavioral_constructs_are_admitted_only_inside_a_blackbox_module() {
        use super::*;
        let module = "AST_MODULE <a.v:2.1-2.9> str='$abstract\\core'\n  ATTR \\blackbox:\n    AST_CONSTANT <a.v:1.4-1.12> bits='00000000000000000000000000000001'(32) range=[31:0] int=1 in_param\n";
        let always = "  AST_ALWAYS <a.v:3.3-3.9>\n    AST_BLOCK <a.v:3.4-3.9>\n";
        let admitted = parse_declarations(&format!("{module}{always}")).unwrap();
        assert!(admitted["core"].blackbox);
        let plain = "AST_MODULE <a.v:5.1-5.9> str='$abstract\\plain'\n";
        let error = parse_declarations(&format!("{module}{always}{plain}{always}")).unwrap_err();
        assert!(
            format!("{error}").contains("AST_ALWAYS at a.v:3.3-3.9"),
            "{error}"
        );
        let error =
            parse_declarations(&format!("{module}{always}AST_ALWAYS <a.v:9.1-9.9>\n")).unwrap_err();
        assert!(
            format!("{error}").contains("at a.v:9.1-9.9"),
            "outside a module: {error}"
        );
        let error = parse_declarations("AST_ALWAYS <a.v:1.1-1.9>\n").unwrap_err();
        assert!(format!("{error}").contains("at a.v:1.1-1.9"), "{error}");
    }
    /// RT-ARCH-771: the probe cache belongs to the executable it probed; a
    /// different executable is probed again.
    #[cfg(unix)]
    #[test]
    fn probe_cache_is_keyed_by_executable() {
        use super::*;
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = |name: &str, version: &str| {
            let path = dir.path().join(name);
            fs::write(&path, format!("#!/bin/sh\necho '{version}'\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let pinned = script("pinned", "Yosys 0.70 (git sha1 28ba3cb92, clang 17)");
        let other = script("other", "Yosys 0.71 (git sha1 abcdef0, clang 17)");
        let mut elaborator = Elaborator::new(&pinned);
        elaborator.probe().expect("pinned stub admits");
        elaborator.executable = other.clone();
        let error = elaborator.probe().unwrap_err();
        match error.downcast_ref::<ToolchainError>() {
            Some(ToolchainError::Unsupported { executable, .. }) => assert_eq!(executable, &other),
            other => panic!("expected the second executable to be probed: {other:?}"),
        }
    }
    #[test]
    fn parse_failure_retains_exact_overlapping_include_alias() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("inc/sub")).unwrap();
        fs::write(dir.path().join("design.v"), "module design; endmodule").unwrap();
        fs::write(dir.path().join("design.json"), r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"include_dirs":["inc","inc/sub"]}"#).unwrap();
        let project = Project::load(dir.path().join("design.v")).unwrap();
        let workspace = tempfile::tempdir().unwrap();
        fs::create_dir_all(workspace.path().join("alias0/sub")).unwrap();
        fs::create_dir(workspace.path().join("alias1")).unwrap();
        fs::write(workspace.path().join("alias0/sub/bad.vh"), "new").unwrap();
        fs::write(workspace.path().join("alias1/bad.vh"), "parsed old").unwrap();
        fs::write(dir.path().join("inc/sub/bad.vh"), "new").unwrap();
        let aliases = vec![
            ("alias0".into(), project.root.join("inc")),
            ("alias1".into(), project.root.join("inc/sub")),
        ];
        let failure = YosysFailure {
            label: "parse".into(),
            log: "alias1/bad.vh:2: ERROR: syntax error".into(),
        };
        let error = locate_parse_failure(failure.into(), &project, &aliases, workspace.path(), &[]);
        assert!(
            error.downcast_ref::<SourceDiagnostic>().is_none(),
            "attached wrong alias bytes: {error:#}"
        );
        assert!(
            error.to_string().contains("source changed during parse"),
            "{error:#}"
        );
    }
}

#[cfg(test)]
mod missing_module_tests {
    use super::*;

    #[test]
    fn a_missing_module_error_names_the_module_cell_and_source_line() {
        let log = "ERROR: Module `\\server' referenced in module `\\top' in cell `\\s0' is not part of the design.\n\
            AST_MODULE </x/design.v:1.1-3.10> str='$abstract\\top'\n  AST_CELL </x/design.v:2.10-2.14> str='\\s0'\n";
        let failure = YosysFailure {
            label: "elaborate".into(),
            log: log.into(),
        };
        let missing = failure.missing_module().unwrap();
        assert_eq!(
            (
                missing.module.as_str(),
                missing.parent.as_str(),
                missing.cell.as_str()
            ),
            ("server", "top", "s0")
        );
        assert_eq!(missing.location.as_deref(), Some("/x/design.v:2"));
        let shown = failure.to_string();
        assert!(
            !shown.contains("AST_MODULE") && shown.contains("computwin library list"),
            "{shown}"
        );
        // Any other failure keeps its first ERROR line and the whole log.
        let other = YosysFailure {
            label: "parse".into(),
            log: "ERROR: syntax error\nrest".into(),
        };
        assert_eq!(
            other.to_string(),
            "Yosys parse failed: ERROR: syntax error:\nERROR: syntax error\nrest"
        );
    }
}

#[cfg(all(test, unix))]
mod budget_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn completed_tool_output_still_obeys_byte_budget() {
        let directory = tempfile::tempdir().unwrap();
        // An existing output also makes this independent of when try_wait observes exit.
        fs::write(directory.path().join("output.json"), vec![b' '; 4096]).unwrap();
        let tool = directory.path().join("completed-tool");
        fs::write(&tool, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        let mut elaborator = Elaborator::new(tool);
        elaborator.limits.max_output_bytes = 1024;
        let error = elaborator.run(directory.path(), &[], "test").unwrap_err();
        assert!(error.is::<ElaborationBudgetExceeded>(), "{error:#}");
    }

    /// The install script is named by full path where the tree holds it and said to ship in the
    /// source repository where it does not.
    #[test]
    fn install_script_remedy_names_the_path_only_where_the_script_exists() {
        let dir = tempfile::tempdir().unwrap();
        let without = install_script_remedy_in(Some(dir.path().to_owned()));
        assert!(
            without.contains("ships in the source repository, not with this binary"),
            "{without}"
        );
        assert!(!without.contains("python3.12"), "{without}");
        assert_eq!(install_script_remedy_in(None), without);
        std::fs::create_dir_all(dir.path().join("tools/verilog")).unwrap();
        std::fs::write(dir.path().join("tools/verilog/install.py"), "").unwrap();
        let with = install_script_remedy_in(Some(dir.path().to_owned()));
        assert!(
            with.contains(&format!(
                "python3.12 {}",
                dir.path().join("tools/verilog/install.py").display()
            )),
            "{with}"
        );
        assert!(with.contains("README.md"), "{with}");
    }
}
