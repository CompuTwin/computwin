//! Embedded static Yosys 0.70 structural elaborator linked into CompuTwin.
use libc::{c_char, c_int};
use std::ffi::CString;

extern "C" {
    fn computwin_yosys_main(argc: c_int, argv: *mut *mut c_char) -> c_int;
}

/// Invoke the embedded Yosys CLI entry point with `argv[0] = "yosys"` and the given arguments.
///
/// Yosys holds process-global state, so callers should invoke this from a dedicated child process
/// (e.g. `computwin __yosys <args>`).
pub fn run_main(args: &[String]) -> i32 {
    let mut c_args: Vec<CString> = Vec::with_capacity(args.len() + 1);
    c_args.push(CString::new("yosys").expect("static string has no NUL"));
    for arg in args {
        c_args.push(CString::new(arg.as_str()).expect("Yosys argument contains NUL byte"));
    }
    let mut ptrs: Vec<*mut c_char> = c_args.iter().map(|s| s.as_ptr() as *mut c_char).collect();
    ptrs.push(std::ptr::null_mut());
    unsafe { computwin_yosys_main(c_args.len() as c_int, ptrs.as_mut_ptr()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_yosys_runs_version_flag() {
        // The driver may call exit(0) for -V. Keep libtest and the assertions in the parent.
        const CHILD: &str = "COMPUTWIN_YOSYS_VERSION_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            std::process::exit(run_main(&["-V".into()]));
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::embedded_yosys_runs_version_flag",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(
            stdout
                .lines()
                .any(|line| line.starts_with("Yosys 0.70 (git sha1 28ba3cb92,")),
            "{stdout}"
        );
    }
}
