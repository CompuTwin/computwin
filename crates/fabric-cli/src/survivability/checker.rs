//! The translation accepts only numeric indexes and uses a fixed, compiled-in theorem.
//! Neither stored Lean source nor a stored success string is executed on replay.
use super::{
    graph::{Facts, Requirement},
    search::Witness,
};
use anyhow::{ensure, Context, Result};
use std::{fmt::Write as _, path::Path, process::Command};

pub(super) const LIBRARY: &str = include_str!("../../../../formal/lean/Survivability.lean");
pub(super) const THEOREM: &str = "CompuTwin.certified";
pub(super) const RELEASE: &str = "4.19.0";
pub(super) const REVISION: &str = "6caaee842e9495688c1567e78c0e68dbb96942aa";

fn run(dir: &Path, args: &[&str]) -> Result<String> {
    let result = Command::new("lean")
        .current_dir(dir)
        .env_remove("LEAN_SYSROOT")
        .env_remove("LEAN_SRC_PATH")
        .env("LEAN_PATH", dir)
        .args(args)
        .output()
        .context("required Lean 4.19.0 checker unavailable on PATH")?;
    let stdout = String::from_utf8(result.stdout)?;
    ensure!(
        result.status.success(),
        "Lean checker failed: {stdout}{}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(stdout)
}

fn check(mut source: String, theorem: &str) -> Result<Vec<String>> {
    let tmp = tempfile::tempdir()?;
    ensure!(
        run(tmp.path(), &["--githash"])?.trim() == REVISION
            && run(tmp.path(), &["--short-version"])?.trim() == RELEASE,
        "unsupported Lean toolchain; expected {RELEASE} at {REVISION}"
    );
    writeln!(source, "#print axioms Instance.{theorem}\nend Instance")?;
    std::fs::write(tmp.path().join("Instance.lean"), source)?;
    let output = run(
        tmp.path(),
        &[
            "--trust=0",
            "-j",
            "1",
            "-DwarningAsError=true",
            "Instance.lean",
        ],
    )?;
    let output = output.trim();
    let no_axioms = format!("'Instance.{theorem}' does not depend on any axioms");
    if output == no_axioms {
        return Ok(vec![]);
    }
    let expected = format!("'Instance.{theorem}' depends on axioms: [");
    let axioms = output
        .strip_prefix(&expected)
        .and_then(|s| s.strip_suffix(']'))
        .context("Lean checker did not attest the intended theorem")?;
    let mut axioms: Vec<_> = axioms.split(", ").map(str::to_owned).collect();
    ensure!(
        axioms
            .iter()
            .all(|a| matches!(a.as_str(), "propext" | "Quot.sound" | "Classical.choice")),
        "unapproved Lean axiom dependency: {axioms:?}"
    );
    axioms.sort();
    Ok(axioms)
}

fn instance(facts: &Facts) -> String {
    // Names stay in the bound projection. Only unsigned integers cross the Lean syntax boundary.
    let mut s = String::from(LIBRARY);
    s.push_str("\nnamespace Instance\nopen CompuTwin\nset_option maxRecDepth 65536\nset_option maxHeartbeats 16000000\n");
    s.push_str("def edges : Array Edge := #[");
    for (a, b, cs) in &facts.edges {
        let medium = if cs.is_empty() {
            ".forwarding".to_owned()
        } else {
            format!(".cable {cs:?}")
        };
        write!(s, "⟨{a},{b},{medium}⟩,").unwrap();
    }
    s.push_str("]\n");
    writeln!(s, "def members : Array Nat := #{:?}", facts.members).unwrap();
    s
}

pub(super) fn verify(facts: &Facts, req: &Requirement, w: &Witness) -> Result<Vec<String>> {
    let count = req
        .budget
        .checked_add(1)
        .context("failure budget overflow")?;
    ensure!(
        w.routes.len() == facts.members.len(),
        "invalid number of member witnesses"
    );
    let mut s = instance(facts);
    let mut colors = String::from("def colors : Array (Array Nat) := #[");
    s.push_str("def paths : Array (Array Route) := #[");
    for routes in &w.routes {
        ensure!(routes.len() == count, "missing required route");
        let mut color = vec![0; facts.cables.len()];
        s.push_str("#[");
        for (k, route) in routes.iter().enumerate() {
            s.push('[');
            for &(edge, to) in route {
                let (_, _, cs) = facts
                    .edges
                    .get(edge)
                    .context("route references an absent edge")?;
                for &c in cs {
                    color[c] = k;
                }
                write!(s, "({edge},{to}),")?;
            }
            s.push_str("],");
        }
        s.push_str("],");
        write!(colors, "#{color:?},")?;
    }
    s.push_str("]\n");
    s.push_str(&colors);
    s.push_str("]\n");
    let n = facts.members.len();
    let root = facts.members[0];
    let k = req.budget;
    writeln!(s,"def member (v : Fin {n}) : Nat := members[v.val]!\ndef color (v : Fin {n}) (c : Nat) := colors[v.val]![c]!\ndef route (v : Fin {n}) (k : Fin {count}) : Route := paths[v.val]![k.val]!")?;
    writeln!(s,"theorem witnesses : ∀ (v : Fin {n}) (k : Fin {count}), checkRoute edges (color v) k.val {root} (member v) (route v k) = true := by decide")?;
    writeln!(s,"theorem resilient (down : List Nat) (budget : down.length ≤ {k}) (a b : Fin {n}) : Reach edges down (member a) (member b) := certified edges member {root} {k} color route witnesses down budget a b")?;
    check(s, "resilient")
}

pub(super) fn verify_cut(
    facts: &Facts,
    req: &Requirement,
    source: usize,
    failed: &[usize],
    side: &[bool],
) -> Result<()> {
    ensure!(
        facts.members.contains(&source) && failed.iter().all(|i| *i < facts.cables.len()),
        "invalid counterexample"
    );
    let mut s = instance(facts);
    let root = facts.members[0];
    writeln!(s,"def down : List Nat := {failed:?}\ndef partition : Array Bool := #{side:?}\ndef side (n : Nat) := partition[n]?.getD false")?;
    writeln!(s,"theorem disconnected : down.length ≤ {} ∧ ¬ Reach edges down {source} {root} := ⟨by decide, cutSound edges down side {source} {root} (by decide) (by decide)⟩", req.budget)?;
    check(s, "disconnected")?;
    Ok(())
}
