use std::{
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{ensure, Context, Result};
use clap::Args;

#[derive(Args)]
#[command(group(clap::ArgGroup::new("input").required(true).args(["plugin", "from_inventory"])))]
pub struct Import {
    /// Inventory provider executable
    #[arg(long)]
    plugin: Option<PathBuf>,
    /// Arguments passed verbatim to the provider after --
    #[arg(last = true, requires = "plugin", value_name = "PROVIDER_ARG")]
    provider_args: Vec<std::ffi::OsString>,
    /// Replay a saved computwin.inventory.v1 document
    #[arg(long)]
    from_inventory: Option<PathBuf>,
    /// Validate the provider output and exit
    #[arg(long, conflicts_with_all = ["design", "apply", "identity_map"])]
    check: bool,
    /// Editable design directory (preview creates no files)
    #[arg(long, required_unless_present = "check")]
    design: Option<PathBuf>,
    /// JSON object mapping source-scoped IDs to previously accepted IDs
    #[arg(long)]
    identity_map: Option<PathBuf>,
    /// Apply changes from the preview with this digest
    #[arg(long, requires = "select")]
    apply: Option<String>,
    /// Comma-separated review IDs, or "all" for all nonconflicting changes
    #[arg(long, requires = "apply")]
    select: Option<String>,
}

pub fn run(args: Import) -> Result<()> {
    let mut cmd = Command::new("python3");
    cmd.args([
        "-I",
        "-c",
        include_str!("import.py"),
        include_str!("inventory.schema.json"),
    ]);
    cmd.arg("--computwin").arg(std::env::current_exe()?);
    if let Some(plugin) = args.plugin {
        cmd.arg("--plugin").arg(plugin);
    }
    if let Some(file) = args.from_inventory {
        cmd.arg("--from-inventory").arg(file);
    }
    if let Some(dir) = args.design {
        cmd.arg("--design").arg(dir);
    }
    if let Some(map) = args.identity_map {
        cmd.arg("--identity-map").arg(map);
    }
    if let Some(token) = args.apply {
        cmd.arg("--apply").arg(token);
    }
    if let Some(ids) = args.select {
        cmd.arg("--select").arg(ids);
    }
    if args.check {
        cmd.arg("--check");
    }
    cmd.arg("--").args(args.provider_args);
    let status = cmd
        .status()
        .context("starting the Python 3 inventory importer")?;
    ensure!(status.success(), "inventory import failed");
    Ok(())
}

/// Project observations with the same physical reader shipped with the CLI. Only inventory
/// projects need Python here. The project supplies data and has no part in selecting the reader.
pub(crate) fn project(snapshot: &Path, project_root: &Path) -> Result<Vec<u8>> {
    let runtime = tempfile::tempdir()?;
    let root = runtime.path();
    std::fs::create_dir(root.join("engine"))?;
    for (name, source) in [
        ("inventory_kit.py", include_str!("import.py")),
        ("project_snapshot.py", include_str!("project_snapshot.py")),
        (
            "engine/model.py",
            include_str!("../../../../physical/engine/model.py"),
        ),
        (
            "engine/physical_port.sql",
            include_str!("../../../../physical/engine/physical_port.sql"),
        ),
        (
            "engine/topology.py",
            include_str!("../../../../physical/engine/topology.py"),
        ),
    ] {
        std::fs::write(root.join(name), source)?;
    }
    let output = Command::new("python3")
        .args(["-I", "-B", "-c", "import sys; sys.path.insert(0, sys.argv.pop(1)); import project_snapshot; project_snapshot.main()"])
        .arg(root)
        .arg(snapshot)
        .arg(project_root)
        .env("COMPUTWIN_BIN", std::env::current_exe()?)
        .output()
        .context("starting the physical inventory reader")?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output.stdout)
}
