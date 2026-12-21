//! `computwin init DIR [--template NAME]`: write a small runnable design that uses the bundled
//! libraries (RT-ARCH-808 findings 21 and 41).

use anyhow::{bail, Context, Result};
use std::path::Path;

/// The starting designs `init --template` writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum Template {
    /// A dual-homed leaf-spine: four servers, two leaves, two spines (the default)
    #[default]
    #[value(name = "leaf-spine")]
    LeafSpine,
    /// Two racks of four dual-homed, dual-fed servers with two ToR switches each, on two
    /// independent power feeds; `simulate --fail-vertex feed_a` lists what loses power
    #[value(name = "dual-rack-power")]
    DualRackPower,
}

impl Template {
    fn design(self) -> &'static str {
        match self {
            Self::LeafSpine => include_str!("init_template/leaf-spine.v"),
            Self::DualRackPower => include_str!("init_template/dual-rack-power.v"),
        }
    }

    fn constraints(self) -> &'static str {
        match self {
            Self::LeafSpine => include_str!("init_template/leaf-spine.tcl"),
            Self::DualRackPower => include_str!("init_template/dual-rack-power.tcl"),
        }
    }

    /// The bundled specification files the template's parts need.
    fn specifications(self) -> &'static [&'static str] {
        match self {
            Self::LeafSpine => &[
                "bundled:specifications/illustrative.json",
                "bundled:specifications/configured/illustrative-gpu-capacity.json",
            ],
            Self::DualRackPower => &[
                "bundled:specifications/illustrative.json",
                "bundled:specifications/configured/illustrative-power.json",
            ],
        }
    }

    fn summary(self) -> &'static str {
        match self {
            Self::LeafSpine => "a dual-homed leaf-spine of four servers",
            Self::DualRackPower => {
                "two racks of four dual-homed, dual-fed servers with two ToR switches each, on two independent power feeds"
            }
        }
    }

    /// What to run next, after validate and build.
    fn next_steps(self) -> &'static str {
        match self {
            Self::LeafSpine => "",
            Self::DualRackPower => {
                "\n  computwin simulate design.graph --fail-vertex feed_a    # what loses power when feed A fails\n  computwin simulate design.graph --fail-vertex 'racks[0]/rack/pdu_a'    # or one PDU"
            }
        }
    }
}

/// The manifest `init` writes: every field a first design sets, with the bundled libraries and
/// specification named by the `bundled:` prefix so it runs from any directory.
fn manifest(template: Template) -> String {
    let specifications = template
        .specifications()
        .iter()
        .map(|file| format!("\"{file}\""))
        .collect::<Vec<_>>()
        .join(",\n    ");
    format!(
        r#"{{
  "format": "{}",
  "top": "design",
  "sources": ["design.v"],
  "library_dirs": ["bundled:libraries/devices", "bundled:libraries/topologies"],
  "specifications": [
    {}
  ],
  "constraints": ["constraints.tcl"]
}}
"#,
        fabric_verilog::project::MANIFEST_FORMAT,
        specifications
    )
}

pub fn run(dir: &Path, template: Template) -> Result<()> {
    let files = [
        ("design.json", manifest(template)),
        ("design.v", template.design().to_string()),
        ("constraints.tcl", template.constraints().to_string()),
    ];
    for (name, _) in &files {
        let path = dir.join(name);
        if path.exists() {
            bail!(
                "{} already exists; computwin init never overwrites. Pick an empty directory",
                path.display()
            );
        }
    }
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    for (name, text) in &files {
        std::fs::write(dir.join(name), text)
            .with_context(|| format!("cannot write {}", dir.join(name).display()))?;
    }
    let design = dir.join("design.v").display().to_string();
    // The design is written either way; a missing or wrong elaborator is only a warning, found
    // by the version probe alone.
    let warning = match fabric_verilog::elaborate::Elaborator::default().probe() {
        Ok(_) => String::new(),
        Err(error) => format!(
            "Warning: the Verilog elaborator is not usable, so validate, build and design will fail until it is.\n{error:#}\n\n"
        ),
    };
    println!(
        "Wrote design.json, design.v and constraints.tcl to {}.\n\
         design.json is the design manifest: the top module, the sources, the bundled libraries and\n\
         specifications (the bundled: prefix) and the constraints. design.v is {}.\n\
         \n\
         {warning}Next:\n  computwin validate {design}\n  computwin build {design} -o design.graph\n  computwin target describe design.graph{}\n  computwin library list    # every bundled module with its ports and parameters\n  computwin init --help     # the other templates",
        dir.display(),
        template.summary(),
        template.next_steps()
    );
    Ok(())
}
