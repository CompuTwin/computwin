//! RT-ARCH-042: `racktwin view --help` names the exact effective listener
//! address and the closed cross-origin policy, and never advertises a wildcard
//! or remote bind.

use std::process::Command;

#[test]
fn view_help_names_the_exact_loopback_boundary() {
    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["view", "--help"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let help = String::from_utf8(result.stdout).unwrap();
    // clap may wrap long help; compare on collapsed whitespace.
    let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
    for required in ["IPv4 loopback 127.0.0.1 only", "no remote bind", "CORS"] {
        assert!(help.contains(required), "missing `{required}`: {help}");
    }
    for forbidden in ["0.0.0.0", "--host", "--bind", "--allow-origin", "--cors"] {
        assert!(
            !help.contains(forbidden),
            "help must not advertise `{forbidden}`: {help}"
        );
    }
}
