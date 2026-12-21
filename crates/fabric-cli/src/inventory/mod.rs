mod input;
mod local;
mod project;
mod render;
mod review;
mod transaction;

pub(crate) use project::project;
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::PathBuf, process::Command};

use anyhow::{ensure, Context, Result};
use clap::Args;

const RECORD: &str = "import-record.json";
const KINDS: [&str; 3] = ["hosts", "interfaces", "cables"];
type Files = BTreeMap<String, String>;

#[derive(clap::Subcommand)]
enum Source {
    /// Capture this Apple silicon Mac or Linux host into a new local target.
    #[command(after_help = "The capture and checked model stay on this computer.")]
    Local {
        /// New private directory for the observations, editable design and host.graph.
        #[arg(default_value = "my-computer")]
        output: PathBuf,
    },
    /// Preview a node group using the current kubectl context. No cluster writes.
    Kubernetes {
        /// Node label selector, for example kubernetes.io/os=linux.
        #[arg(short = 'l', long)]
        selector: String,
        /// Use this kubectl context instead of the current one.
        #[arg(long)]
        context: Option<String>,
        /// Local design directory. The preview writes no files.
        #[arg(long, default_value = "cluster")]
        design: PathBuf,
        /// Apply reviewed changes locally using the preview digest.
        #[arg(long, requires = "select")]
        apply: Option<String>,
        /// Comma-separated review IDs, or all for all nonconflicting changes.
        #[arg(long, requires = "apply")]
        select: Option<String>,
    },
    /// Turn a cable survey into an editable design. Review any unclassified devices.
    Sheet(crate::cutsheet_bootstrap::BootstrapArgs),
}

#[derive(Args)]
#[command(
    before_help = "Start here:\n  computwin import local\n  computwin import kubernetes -l kubernetes.io/os=linux\n  computwin import sheet links.csv --devices devices.json"
)]
#[command(subcommand_negates_reqs = true, args_conflicts_with_subcommands = true)]
#[command(group(clap::ArgGroup::new("input").required(true).args(["plugin", "from_inventory"])))]
pub struct Import {
    #[command(subcommand)]
    source: Option<Source>,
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

pub fn run(mut args: Import) -> Result<()> {
    let doc = match args.source.take() {
        Some(Source::Local { output }) => return local::run(&output),
        Some(Source::Sheet(sheet)) => return crate::cutsheet_bootstrap::run(sheet),
        Some(Source::Kubernetes {
            selector,
            context,
            design,
            apply,
            select,
        }) => {
            args.design = Some(design);
            args.apply = apply;
            args.select = select;
            input::kubernetes(&selector, context)?
        }
        None => {
            let raw = if let Some(path) = &args.plugin {
                let result = Command::new(path)
                    .args(&args.provider_args)
                    .stderr(std::process::Stdio::inherit())
                    .output()
                    .with_context(|| format!("starting provider {}", path.display()))?;
                ensure!(
                    result.status.success(),
                    "provider {} failed ({})",
                    path.display(),
                    result.status
                );
                result.stdout
            } else {
                let path = args
                    .from_inventory
                    .as_deref()
                    .context("provide an inventory file or provider")?;
                std::fs::read(path).with_context(|| format!("reading {}", path.display()))?
            };
            input::load(&raw)?
        }
    };
    input::validate(&doc)?;
    if args.check {
        println!("valid computwin.inventory.v1");
        return Ok(());
    }
    let dir = args
        .design
        .as_deref()
        .context("provide --design DIR for a review")?;
    let mappings = match &args.identity_map {
        Some(path) => input::load(&std::fs::read(path)?)?,
        None => json!({}),
    };
    let review = transaction::run(
        dir,
        &doc,
        &mappings,
        args.apply.as_deref().zip(args.select.as_deref()),
    )?;
    println!("{review:#}");
    Ok(())
}

// Keep the v1 preview digest and generated project byte-compatible, including
// Python's sorted keys, ASCII string escapes and trailing newline.
fn dump(value: &Value) -> String {
    let mut sorted = value.clone();
    sorted.sort_all_objects();
    let pretty = format!("{sorted:#}\n");
    if pretty.bytes().all(|b| b < 127) {
        return pretty;
    }
    let mut result = String::with_capacity(pretty.len());
    for unit in pretty.encode_utf16() {
        if unit < 127 {
            result.push(unit as u8 as char)
        } else {
            use std::fmt::Write;
            write!(&mut result, "\\u{unit:04x}").unwrap();
        }
    }
    result
}
