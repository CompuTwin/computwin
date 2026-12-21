//! Turn OS observations into an ordinary design, then use the checked CLI build.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, path::Path, process::Command};

#[cfg(all(test, not(target_os = "linux")))]
#[path = "linux.rs"]
mod linux;
#[cfg(target_os = "macos")]
#[path = "apple.rs"]
mod platform;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;

#[derive(Default)]
struct Machine {
    observation: Value,
    specs: Vec<Value>,
    declarations: Vec<String>,
    body: Vec<String>,
    profiles: Option<Value>,
    summary: Vec<String>,
    memory: Option<u64>,
    line_sizes: BTreeSet<u64>,
}

fn timestamp() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

impl Machine {
    fn module(&mut self, module: &str, spec: Value) {
        self.declarations.push(format!(
            "(* blackbox, rt_spec={} *) module {module}; endmodule",
            spec["id"]
        ));
        self.specs.push(spec);
    }

    fn host(&mut self, module: &str, spec: Value) {
        self.declarations
            .push(format!("(* rt_spec={} *) module {module};", spec["id"]));
        self.declarations
            .extend(self.body.drain(..).map(|line| format!("    {line}")));
        self.declarations.push(format!(
            "endmodule\nmodule design; {module} host(); endmodule\n"
        ));
        self.specs.push(spec);
    }

    fn save(&self, root: &Path) -> Result<()> {
        let design = root.join("design");
        fs::create_dir(&design)?;
        let write = |path: &Path, data: &Value| fs::write(path, format!("{data:#}\n"));
        write(&design.join("host.json"), &self.observation)?;
        write(
            &design.join("design.json"),
            &json!({
                "format":"computwin.design.v1", "top":"design", "sources":["design.v"],
                "specifications":["specifications.json"]
            }),
        )?;
        write(
            &design.join("specifications.json"),
            &json!({
                "format":"computwin.specifications.v1","components":self.specs
            }),
        )?;
        fs::write(design.join("design.v"), self.declarations.join("\n"))?;
        if let Some(profiles) = &self.profiles {
            write(&root.join("memdev.json"), profiles)?;
        }
        Ok(())
    }
}

pub(super) fn run(root: &Path) -> Result<()> {
    ensure!(
        !root.try_exists()? && !root.is_symlink(),
        "{} already exists. Use its host.graph or choose a new output directory.",
        root.display()
    );
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let model = platform::capture()?;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let model: Machine = anyhow::bail!("local import supports Apple silicon Macs and Linux");

    let mut dir = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir.mode(0o700);
    }
    if let Some(parent) = root.parent() {
        dir.recursive(true).create(parent)?;
    }
    dir.recursive(false)
        .create(root)
        .with_context(|| format!("creating a new directory at {}", root.display()))?;
    model.save(root)?;
    let executable = std::env::current_exe()?;
    let target = root.join("host.graph");
    let build = Command::new(&executable)
        .arg("build")
        .arg(root.join("design/design.v"))
        .args(["--require-checked", "-o"])
        .arg(&target)
        .output()
        .context("building the observed machine")?;
    ensure!(
        build.status.success(),
        "checked build failed. Observations retained in {}\n{}{}",
        root.display(),
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let check = Command::new(executable)
        .args(["target", "brief"])
        .arg(&target)
        .output()?;
    ensure!(
        check.status.success(),
        "could not reopen {}: {}",
        target.display(),
        String::from_utf8_lossy(&check.stderr)
    );
    for line in model.summary {
        println!("{line}");
    }
    if let Some(bytes) = model.memory {
        if bytes >= 1 << 30 {
            let size = format!("{:.2}", bytes as f64 / (1u64 << 30) as f64);
            println!(
                "{} GiB memory",
                size.trim_end_matches('0').trim_end_matches('.')
            );
        } else {
            println!("{bytes} bytes memory");
        }
    }
    for bytes in &model.line_sizes {
        println!("Data cache line size {bytes} bytes");
    }
    println!(
        "\nLocal observations: {}",
        root.join("design/host.json").display()
    );
    println!("Checked target: {}", target.display());
    println!("Network wiring and runtime performance remain unverified.");
    if let Some(name) = target.to_str().filter(|s| {
        s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_./-".contains(&c))
    }) {
        println!("Inspect again: computwin target brief {name}");
    }
    if model.line_sizes.len() == 1 {
        let line = model.line_sizes.first().unwrap();
        println!("Ask your agent: Could two workers update data on the same {line}-byte cache line? Check their layout and suggest a benchmark.");
    }
    Ok(())
}
