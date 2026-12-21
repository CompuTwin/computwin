//! One interpreter invocation path; only externally pinned installations support replay.
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    process::Command,
};

/// The Tcl constraint profile; persisted constraint evidence must carry exactly this token.
pub const TCL_PROFILE: &str = "computwin.tcl.v1";
/// The format of the installed toolchain manifest (`toolchain.json`) a pinned Tcl accepts.
pub const INSTALLED_VERILOG_FORMAT: &str = "computwin.installed-verilog.v1";

/// Runtime identity relative to an explicit deployment trust pin, never artifact authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TclIdentity {
    pub installation_manifest_sha256: String,
    pub evaluator_sha256: String,
    pub version: String,
}

#[derive(Debug, Clone)]
pub struct TclTool {
    installation: Option<(PathBuf, TclIdentity)>,
}
impl TclTool {
    /// Existing diagnostic evaluation. Ambient tools cannot establish replay capability.
    pub fn ambient() -> Self {
        Self { installation: None }
    }

    /// `trusted_manifest_sha256` must come from trusted deployment policy, not the model.
    /// The host OS and this read-only installation remain trusted during execution.
    pub fn pinned(
        root: &Path,
        trusted_manifest_sha256: &str,
        trusted_evaluator_sha256: &str,
    ) -> Result<Self> {
        ensure!(
            trusted_evaluator_sha256 == evaluator_sha256(),
            "Tcl evaluator differs from trusted profile pin"
        );
        ensure!(
            trusted_manifest_sha256.len() == 64
                && trusted_manifest_sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "invalid trusted Tcl manifest pin"
        );
        let root = root.canonicalize()?;
        verify_installation(&root, trusted_manifest_sha256)?;
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("toolchain.json"))?)?;
        fabric_model::format_id::admit_format(
            "installed Verilog toolchain",
            manifest["format"].as_str().unwrap_or_default(),
            INSTALLED_VERILOG_FORMAT,
        )
        .map_err(anyhow::Error::msg)?;
        ensure!(
            manifest["tcl"] == "9.0.4" && manifest["python"] == "3.13.16",
            "unsupported pinned Tcl implementation profile: expected {INSTALLED_VERILOG_FORMAT} with Tcl 9.0.4 and Python 3.13.16; reinstall the native toolchain"
        );
        let identity = TclIdentity {
            installation_manifest_sha256: trusted_manifest_sha256.into(),
            evaluator_sha256: evaluator_sha256(),
            version: "9.0.4".into(),
        };
        Ok(Self {
            installation: Some((root, identity)),
        })
    }
    pub fn identity(&self) -> Result<&TclIdentity> {
        self.installation
            .as_ref()
            .map(|(_, id)| id)
            .context("unpinned Tcl interpreter cannot establish replay")
    }
    pub(crate) fn uses_embedded(&self) -> bool {
        self.installation.is_none() && std::env::var_os("COMPUTWIN_EXTERNAL_TCL").is_none()
    }
    pub(crate) fn command(&self) -> Result<Command> {
        if let Some((root, id)) = &self.installation {
            verify_installation(root, &id.installation_manifest_sha256)?;
            let mut command = Command::new(root.join("bin/tclsh"));
            command.env_clear().env("PATH", "/usr/bin:/bin");
            Ok(command)
        } else {
            // Resolve once so diagnostics identify the same interpreter we
            // actually invoke, rather than just the generic `tclsh` name.
            let executable = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .map(|directory| directory.join("tclsh"))
                .find(|path| {
                    let Ok(metadata) = path.metadata() else {
                        return false;
                    };
                    if !metadata.is_file() {
                        return false;
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        metadata.permissions().mode() & 0o111 != 0
                    }
                    #[cfg(not(unix))]
                    {
                        true
                    }
                })
                .unwrap_or_else(|| PathBuf::from("tclsh"));
            Ok(Command::new(executable))
        }
    }
    pub(crate) fn verify_after(&self, version: &str) -> Result<()> {
        if let Some((root, id)) = &self.installation {
            ensure!(
                version == id.version,
                "pinned Tcl runtime version differs from artifact identity"
            );
            ensure!(
                id.evaluator_sha256 == evaluator_sha256(),
                "Tcl evaluator identity changed"
            );
            verify_installation(root, &id.installation_manifest_sha256)?;
        }
        Ok(())
    }
}

pub fn evaluator_sha256() -> String {
    // Include both driver protocol and Rust serialization/decoding logic.
    let mut h = Sha256::new();
    let [constraints, domains, diagnostics] = fabric_design::constraint_source_bytes();
    for bytes in [
        include_bytes!("constraints.tcl").as_slice(),
        include_bytes!("constraints_sets.tcl").as_slice(),
        include_bytes!("constraints.rs").as_slice(),
        include_bytes!("tcl_tool.rs").as_slice(),
        include_bytes!("constraints_query.rs").as_slice(),
        include_bytes!("constraints_paths.rs").as_slice(),
        include_bytes!("constraints_pattern.rs").as_slice(),
        include_bytes!("constraints_variants.rs").as_slice(),
        constraints,
        domains,
        diagnostics,
    ]
    .into_iter()
    .chain(fabric_tcl_sys::evaluator_source_bytes())
    .chain([TCL_PROFILE.as_bytes()])
    {
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    }
    format!("{h:x}", h = h.finalize())
}
fn file_digest(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        h.update(&buffer[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}
fn verify_installation(root: &Path, pin: &str) -> Result<()> {
    ensure!(
        file_digest(&root.join("SHA256SUMS"))? == pin,
        "Tcl artifact manifest differs from trusted pin"
    );
    let text = fs::read_to_string(root.join("SHA256SUMS"))?;
    let mut expected = BTreeMap::new();
    for line in text.lines() {
        let (digest, name) = line
            .split_once("  ")
            .context("malformed Tcl artifact manifest")?;
        ensure!(
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "invalid Tcl artifact digest"
        );
        ensure!(
            !name.is_empty()
                && Path::new(name)
                    .components()
                    .all(|c| matches!(c, Component::Normal(_))),
            "unsafe Tcl artifact path"
        );
        ensure!(
            expected
                .insert(name.to_owned(), digest.to_owned())
                .is_none(),
            "duplicate Tcl artifact path"
        );
    }
    let mut actual = BTreeMap::new();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let metadata = fs::symlink_metadata(&path)?;
            ensure!(
                path.canonicalize()?.starts_with(root),
                "Tcl artifact symlink escapes installation"
            );
            if path.is_dir() {
                ensure!(
                    !metadata.file_type().is_symlink(),
                    "Tcl directory symlink unsupported"
                );
                pending.push(path);
            } else {
                ensure!(path.is_file(), "unsupported Tcl artifact file type");
                let name = path
                    .strip_prefix(root)?
                    .to_str()
                    .context("non-UTF-8 Tcl artifact path")?
                    .to_owned();
                if name != "SHA256SUMS" {
                    actual.insert(name, file_digest(&path)?);
                }
            }
        }
    }
    ensure!(
        actual == expected,
        "Tcl installed artifact closure differs from manifest"
    );
    for required in [
        "bin/tclsh",
        "run_tcl.py",
        "python/bin/python3",
        "toolchain.json",
    ] {
        ensure!(
            expected.contains_key(required),
            "Tcl artifact lacks required runtime input {required}"
        );
    }
    Ok(())
}
