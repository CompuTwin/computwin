use std::{path::Path, process::Command};

fn computwin() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_computwin"))
}

fn repo_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

#[test]
fn embedded_yosys_and_tcl_work_without_external_tools_on_path() {
    let version = Command::new(computwin())
        .arg("__yosys")
        .arg("-V")
        .env_clear()
        .env("PATH", "/nonexistent")
        .output()
        .expect("run computwin __yosys -V");
    assert!(
        version.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&version.stderr)
    );
    let stdout = String::from_utf8_lossy(&version.stdout);
    assert!(
        fabric_verilog::elaborate::is_supported_yosys_version(stdout.trim()),
        "unexpected embedded Yosys version: {stdout:?}"
    );

    let design = repo_root().join("examples/designs/minimal-leaf-spine/design.v");

    for frontend in [None, Some("yosys")] {
        let mut cmd = Command::new(computwin());
        cmd.arg("validate")
            .arg(&design)
            .env_clear()
            .env("PATH", "/nonexistent");
        if let Some(fe) = frontend {
            cmd.env("COMPUTWIN_FRONTEND", fe);
        }
        let out = cmd.output().expect("run PATH-free validate");
        assert!(
            out.status.success(),
            "frontend={frontend:?} failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
    }

    let tmp = tempfile::tempdir().unwrap();
    let graph = tmp.path().join("minimal.graph");
    let build = Command::new(computwin())
        .args(["build"])
        .arg(&design)
        .args(["-o"])
        .arg(&graph)
        .env_clear()
        .env("PATH", "/nonexistent")
        .output()
        .expect("run PATH-free build");
    assert!(
        build.status.success(),
        "build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr),
    );

    let inspect = Command::new(computwin())
        .args(["inspect"])
        .arg(&graph)
        .env_clear()
        .env("PATH", "/nonexistent")
        .output()
        .expect("run PATH-free inspect");
    assert!(
        inspect.status.success(),
        "inspect failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&inspect.stdout),
        String::from_utf8_lossy(&inspect.stderr),
    );
}
