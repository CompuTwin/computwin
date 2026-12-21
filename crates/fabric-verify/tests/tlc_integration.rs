//! Integration tests that shell out to the TLC model checker for all TLA+ specs.
//!
//! These tests require a usable `tlc` command and Java runtime. If either is
//! unavailable, the tests print a skip message and return.
//!
//! Run with: `cargo test -p fabric-verify --test tlc_integration`

use std::path::Path;
use std::process::Command;
use std::sync::Mutex;

static TLC_LOCK: Mutex<()> = Mutex::new(());

#[test]
#[cfg(unix)]
fn tlc_worker_budget_reaches_the_process_and_rejects_invalid_values() {
    use std::os::unix::fs::PermissionsExt;

    // Separate harness processes isolate environment changes from the real
    // model tests, including when this binary runs with multiple test threads.
    let root = std::env::temp_dir().join(format!("computwin-tlc-workers-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    let tlc = root.join("tlc");
    std::fs::write(
        &tlc,
        "#!/bin/sh\nif [ \"$1\" = --help ]; then echo TLC; exit 0; fi\nprintf '%s\\n' \"$@\" > \"$TLC_TEST_CAPTURE\"\nprintf '%s\\n' \"$JAVA_TOOL_OPTIONS\" >> \"$TLC_TEST_CAPTURE\"\necho 'Model checking completed. No error has been found.'\n",
    )
    .unwrap();
    std::fs::set_permissions(&tlc, std::fs::Permissions::from_mode(0o755)).unwrap();
    let capture = root.join("arguments");
    for (workers, expected) in [
        (None, Some("1")),
        (Some("3"), Some("3")),
        (Some("auto"), None),
        (Some("0"), None),
        (Some("-1"), None),
        (Some(""), None),
        (Some("1.5"), None),
        (Some(" 2"), None),
        (Some("+2"), None),
        (Some("999999999999999999999999999"), None),
    ] {
        let _ = std::fs::remove_file(&capture);
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--ignored",
                "--exact",
                "tlc_intent_expansion",
                "--nocapture",
            ])
            .env("PATH", &root)
            .env("TLC_REQUIRED", "1")
            .env("TLC_META_ROOT", root.join("metadata"))
            .env("TLC_TEST_CAPTURE", &capture)
            .env("JAVA_TOOL_OPTIONS", "-Dexisting.option=preserved")
            .env_remove("TLC_WORKERS");
        if let Some(workers) = workers {
            command.env("TLC_WORKERS", workers);
        }
        let output = command.output().unwrap();
        if let Some(expected) = expected {
            assert!(output.status.success(), "{workers:?}: {output:?}");
            let arguments = std::fs::read_to_string(&capture).unwrap();
            assert!(
                arguments.contains(&format!("-workers\n{expected}\n")),
                "{arguments}"
            );
            assert!(
                arguments.contains(&format!(
                    "-Dexisting.option=preserved -XX:ActiveProcessorCount={expected}"
                )),
                "{arguments}"
            );
            assert!(arguments.contains("-deadlock\n"), "{arguments}");
        } else {
            assert!(!output.status.success(), "accepted TLC_WORKERS={workers:?}");
            assert!(!capture.exists(), "launched TLC with invalid worker budget");
            assert!(
                String::from_utf8_lossy(&output.stderr)
                    .contains("TLC_WORKERS must be a positive integer"),
                "{output:?}"
            );
        }
    }
}

fn workspace_root() -> std::path::PathBuf {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    Path::new(manifest_dir)
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn tlc_candidate_works(candidate: &str) -> bool {
    let output = match Command::new(candidate).arg("--help").output() {
        Ok(output) => output,
        Err(_) => return false,
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{}\n{}", stdout, stderr);
    if combined.contains("Unable to locate a Java Runtime")
        || combined.contains("No Java runtime present")
        || combined.contains("could not find java")
    {
        return false;
    }
    output.status.success()
        || combined.contains("TLC")
        || combined.contains("Usage")
        || combined.contains("usage")
}

fn find_tlc() -> Option<String> {
    // Check PATH first
    if tlc_candidate_works("tlc") {
        return Some("tlc".to_string());
    }
    // Fallback: ~/tools/tla/tlc (project convention)
    if let Some(home) = std::env::var_os("HOME") {
        let fallback = Path::new(&home).join("tools/tla/tlc");
        let fallback = fallback.to_string_lossy().to_string();
        if Path::new(&fallback).exists() && tlc_candidate_works(&fallback) {
            return Some(fallback);
        }
    }
    None
}

fn tlc_required() -> bool {
    matches!(
        std::env::var("TLC_REQUIRED").as_deref(),
        Ok("1" | "true" | "TRUE" | "yes" | "YES" | "on" | "ON")
    )
}

fn run_tlc(spec: &str, config: &str) {
    // TLC's standard-module loading and default filesystem state are not safe
    // to exercise concurrently from multiple test threads.
    let _guard = TLC_LOCK.lock().expect("TLC integration lock poisoned");

    // The workspace runner reserves one process slot for this binary. Never
    // let TLC's automatic host CPU detection escape that allocation.
    let workers = match std::env::var("TLC_WORKERS") {
        Err(std::env::VarError::NotPresent) => 1,
        value => value
            .ok()
            .filter(|value| !value.is_empty() && value.bytes().all(|c| c.is_ascii_digit()))
            .and_then(|value| value.parse::<i32>().ok())
            .filter(|value| *value > 0)
            .expect("TLC_WORKERS must be a positive integer within the JVM processor-count range"),
    };
    let mut java_options = std::env::var_os("JAVA_TOOL_OPTIONS").unwrap_or_default();
    java_options.push(format!(" -XX:ActiveProcessorCount={workers}"));

    let tla_dir = workspace_root().join("formal/tla");
    let spec_path = tla_dir.join(spec);
    let config_path = tla_dir.join(config);

    if !spec_path.exists() || !config_path.exists() {
        let msg = format!(
            "formal TLA+ files are not present in this checkout for {}/{}",
            spec, config
        );
        if tlc_required() {
            panic!("{msg}");
        }
        eprintln!("skipping TLC test: {msg}");
        return;
    }

    let Some(tlc) = find_tlc() else {
        let msg = format!(
            "usable tlc command or Java runtime not found for {}/{}",
            spec, config
        );
        if tlc_required() {
            panic!("{msg}");
        }
        eprintln!("skipping TLC test: {msg}");
        return;
    };

    let meta_name = format!("{spec}-{config}")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>();
    // Unset: a unique scratch directory for this call, removed when it ends.
    let scratch;
    let meta_root = match std::env::var_os("TLC_META_ROOT") {
        Some(root) => std::path::PathBuf::from(root),
        None => {
            scratch = tempfile::Builder::new()
                .prefix("computwin-tlc-states-")
                .tempdir()
                .unwrap();
            scratch.path().to_path_buf()
        }
    };
    let meta_dir = meta_root.join(meta_name);
    let _ = std::fs::remove_dir_all(&meta_dir);
    std::fs::create_dir_all(&meta_dir).unwrap_or_else(|e| {
        panic!(
            "failed to create TLC metadata directory {}: {}",
            meta_dir.display(),
            e
        )
    });

    let output = Command::new(&tlc)
        .arg(spec_path.to_str().unwrap())
        .arg("-config")
        .arg(config_path.to_str().unwrap())
        .arg("-metadir")
        .arg(meta_dir.to_str().unwrap())
        .arg("-workers")
        .arg(workers.to_string())
        .arg("-deadlock") // Suppress deadlock check for terminating specs
        .env("JAVA_TOOL_OPTIONS", java_options)
        .current_dir(&tla_dir)
        .output()
        .expect(
            "Failed to run tlc — install TLA+ tools: \
             https://github.com/tlaplus/tlaplus/releases",
        );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "TLC failed on {}/{}:\nstdout:\n{}\nstderr:\n{}",
        spec,
        config,
        stdout,
        stderr,
    );

    assert!(
        stdout.contains("No error has been found") || stdout.contains("Model checking completed"),
        "TLC did not confirm success for {}/{}:\n{}",
        spec,
        config,
        stdout,
    );
}

#[test]
#[ignore]
fn tlc_intent_expansion() {
    run_tlc("IntentExpansion.tla", "IntentExpansion.cfg");
}

#[test]
#[ignore]
fn tlc_intent_expansion_3tier() {
    run_tlc("IntentExpansion.tla", "IntentExpansion_3tier.cfg");
}

#[test]
#[ignore]
fn tlc_intent_expansion_negative() {
    run_tlc("IntentExpansion.tla", "IntentExpansion_negative.cfg");
}

#[test]
#[ignore]
fn tlc_reconciliation() {
    run_tlc("Reconciliation.tla", "Reconciliation.cfg");
}

#[test]
#[ignore]
fn tlc_mate_key_reconciliation() {
    run_tlc("MateKeyReconciliation.tla", "MateKeyReconciliation.cfg");
}

#[test]
#[ignore]
fn tlc_expansion_pipeline() {
    run_tlc("ExpansionPipeline.tla", "ExpansionPipeline.cfg");
}

#[test]
#[ignore]
fn tlc_panel_allocation() {
    run_tlc("PanelAllocation.tla", "PanelAllocation.cfg");
}

#[test]
#[ignore]
fn tlc_panel_domain_allocation() {
    run_tlc("PanelDomainAllocation.tla", "PanelDomainAllocation.cfg");
}

#[test]
#[ignore]
fn tlc_pipeline_composition() {
    run_tlc("PipelineComposition.tla", "PipelineComposition.cfg");
}

#[test]
#[ignore]
fn tlc_graph_reachability() {
    run_tlc("GraphReachability.tla", "GraphReachability.cfg");
}
