//! Lock, review and publish one editable inventory. The digest covers the
//! destination, the entire observation, the current files and proposed deltas.
use super::{
    dump, render,
    review::{self, Record},
    Files, RECORD,
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, io::ErrorKind, path::Path, process::Command};
use tempfile::TempDir;

const MANAGED: [&str; 5] = [
    "design.v",
    "design.json",
    "specifications.json",
    "constraints.tcl",
    RECORD,
];

fn snapshot(dir: &Path) -> Result<Files> {
    ensure!(!dir.is_symlink(), "design directory is a symlink");
    let mut files = Files::new();
    for name in MANAGED {
        let path = dir.join(name);
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        ensure!(
            !meta.is_symlink(),
            "cannot import through symlink {}",
            path.display()
        );
        ensure!(meta.is_file(), "expected regular file {}", path.display());
        files.insert(name.into(), fs::read_to_string(path)?);
    }
    Ok(files)
}

fn manual_edits(base: &Files, current: &Files) -> Value {
    let mut changes = json!({});
    for (name, old) in base {
        if current.get(name) == Some(old) {
            continue;
        }
        let new = current.get(name).map(String::as_str).unwrap_or("");
        let a: Vec<_> = old.lines().collect();
        let b: Vec<_> = new.lines().collect();
        let prefix = a.iter().zip(&b).take_while(|(l, r)| l == r).count();
        let suffix = a[prefix..]
            .iter()
            .rev()
            .zip(b[prefix..].iter().rev())
            .take_while(|(l, r)| l == r)
            .count();
        let start = prefix.saturating_sub(3);
        let mut delta = format!("--- accepted/{name}\n+++ editable/{name}\n");
        let tail = suffix.saturating_sub(3);
        let hunk = |n: usize| {
            let count = n - start - tail;
            format!("{},{}", start + usize::from(count > 0), count)
        };
        delta.push_str(&format!("@@ -{} +{} @@\n", hunk(a.len()), hunk(b.len())));
        for (marker, lines) in [
            (' ', &a[start..prefix]),
            ('-', &a[prefix..a.len() - suffix]),
            ('+', &b[prefix..b.len() - suffix]),
            (' ', &b[b.len() - suffix..b.len() - tail]),
        ] {
            for line in lines {
                delta.push(marker);
                delta.push_str(line);
                delta.push('\n');
            }
        }
        if old.ends_with('\n') != new.ends_with('\n') {
            delta.push_str("\\ Final newline changed\n");
        }
        changes[name] = json!(delta);
    }
    changes
}

// As in the original provider contract, git is only needed when both the
// inventory and the author changed the same generated file.
fn reconcile(base: &Files, current: &Files, incoming: &Files) -> Result<(Files, Value)> {
    let mut result = Files::new();
    let mut conflicts = json!({});
    for (name, new) in incoming {
        let old = base.get(name);
        let local = current.get(name);
        if local == old || local == Some(new) {
            result.insert(name.clone(), new.clone());
            continue;
        }
        if old == Some(new) {
            if let Some(text) = local {
                result.insert(name.clone(), text.clone());
            }
            continue;
        }
        if let (Some(local), Some(old)) = (local, old) {
            let tmp = TempDir::new()?;
            let mut cmd = Command::new("git");
            cmd.args(["merge-file", "-p", "--diff3"]);
            for (part, text) in [("design", local), ("accepted", old), ("inventory", new)] {
                let path = tmp.path().join(part);
                fs::write(&path, text)?;
                cmd.arg(path);
            }
            let merge = cmd
                .output()
                .context("a three-way merge of manual edits requires git")?;
            if merge.status.success() {
                result.insert(name.clone(), String::from_utf8(merge.stdout)?);
                continue;
            }
        }
        conflicts[name] = json!({"accepted":old,"design":local,"incoming":new});
    }
    Ok((result, conflicts))
}

fn stage(parent: &Path, files: &Files) -> Result<TempDir> {
    let stage = TempDir::new_in(parent)?;
    for (name, text) in files {
        ensure!(MANAGED.contains(&name.as_str()), "invalid managed filename");
        fs::write(stage.path().join(name), text)?;
    }
    Ok(stage)
}

fn check_design(directory: &Path, parent: &Path, files: &Files) -> Result<()> {
    let proposed = stage(parent, files)?;
    #[cfg(unix)]
    if directory.exists() {
        for entry in fs::read_dir(directory)? {
            let child = entry?;
            if !MANAGED.iter().any(|name| child.file_name() == *name) {
                std::os::unix::fs::symlink(child.path(), proposed.path().join(child.file_name()))?;
            }
        }
    }
    let graph = TempDir::new()?;
    let result = Command::new(std::env::current_exe()?)
        .arg("build")
        .arg(proposed.path().join("design.v"))
        .arg("-o")
        .arg(graph.path().join("model"))
        .output()?;
    ensure!(
        result.status.success(),
        "candidate design failed its native build:\n{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(())
}

fn publish(dir: &Path, parent: &Path, previous: &Files, output: &Files) -> Result<()> {
    let tmp = stage(parent, output)?;
    ensure!(
        snapshot(dir)? == *previous,
        "stale preview: design changed during apply"
    );
    if !dir.try_exists()? {
        fs::rename(tmp.path(), dir)?;
        return Ok(());
    }
    let mut changes = Vec::new();
    for (name, text) in output {
        if previous.get(name) == Some(text) {
            continue;
        }
        let dest = dir.join(name);
        let before = tmp.path().join(format!("{name}.before"));
        if previous.contains_key(name) {
            fs::hard_link(&dest, &before)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = dest.metadata()?.permissions().mode() & 0o777;
                fs::set_permissions(tmp.path().join(name), fs::Permissions::from_mode(mode))?;
            }
        }
        changes.push((tmp.path().join(name), dest, before));
    }
    for (i, (src, dest, _)) in changes.iter().enumerate() {
        if let Err(e) = fs::rename(src, dest) {
            for (_, written, backup) in changes[..i].iter().rev() {
                let restore = if backup.exists() {
                    fs::rename(backup, written)
                } else {
                    fs::remove_file(written)
                };
                if let Err(restore) = restore {
                    anyhow::bail!(
                        "publish failed ({e}), recovery failed ({restore}). Backup in {}",
                        tmp.keep().display()
                    );
                }
            }
            return Err(e.into());
        }
    }
    Ok(())
}

pub(super) fn run(
    dir: &Path,
    doc: &Value,
    mappings: &Value,
    apply: Option<(&str, &str)>,
) -> Result<Value> {
    let directory = std::path::absolute(dir)?;
    let parent = directory
        .parent()
        .context("choose a design directory below the filesystem root")?;
    let lock = fs::File::open(parent).with_context(|| format!("opening {}", parent.display()))?;
    if apply.is_some() {
        lock.lock()?;
    } else {
        lock.lock_shared()?;
    }
    let files = snapshot(&directory)?;
    let record = Record::load(files.get(RECORD))?;
    let changes = review::changes(doc, &record, mappings)?;
    let token = format!(
        "{:x}",
        Sha256::digest(dump(&json!([directory, doc, files, mappings, changes])).as_bytes())
    );
    let base = &record.generated;
    if let Some((expected, ids)) = apply {
        ensure!(
            expected == token,
            "stale preview: inventory, mapping or design changed"
        );
        let selected = review::select(&changes, ids, &record)?;
        if selected.is_empty() {
            return Ok(json!({"applied":[]}));
        }
        let mut result = review::accept(record.clone(), selected.iter().copied())?;
        result.generated = render::render(&result.objects)?;
        let (mut output, conflicts) = reconcile(base, &files, &result.generated)?;
        let conflicts = conflicts
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        ensure!(
            conflicts.is_empty(),
            "manual design conflict: {}",
            conflicts.join(", ")
        );
        result.gaps = render::gaps(&result.objects)?;
        output.insert(RECORD.into(), dump(&serde_json::to_value(&result)?));
        check_design(&directory, parent, &output)?;
        publish(&directory, parent, &files, &output)?;
        return Ok(json!({"applied":selected.iter().map(|c|&c["id"]).collect::<Vec<_>>()}));
    }
    let result = review::accept(record.clone(), &changes)?;
    let conflicts = match render::render(&result.objects) {
        Ok(incoming) => reconcile(base, &files, &incoming)?.1,
        Err(e) => json!({"selection":e.to_string()}),
    };
    let mut review = json!({"preview":token,"unknowns":render::gaps(&result.objects)?,
        "manual_edits":manual_edits(base,&files),"design_conflicts":conflicts});
    for group in ["new_objects", "resolved_facts", "conflicts"] {
        review[group] = json!(changes
            .iter()
            .filter(|c| c["group"] == group)
            .collect::<Vec<_>>());
    }
    Ok(review)
}
