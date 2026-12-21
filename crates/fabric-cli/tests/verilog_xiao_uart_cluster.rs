use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn computwin(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}

fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn xiao_uart_cluster_ports_and_routes_reopen_without_source() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let staged = root.join("source");
    fs::create_dir(&staged).unwrap();
    let example =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/xiao-uart-cluster");
    for file in [
        "design.v",
        "design.json",
        "specifications.json",
        "constraints.tcl",
    ] {
        fs::copy(example.join(file), staged.join(file)).unwrap();
    }

    success(computwin(
        root,
        &[
            "build",
            "source/design.v",
            "-o",
            "built.graph",
            "--require-checked",
        ],
    ));
    let boards = ["carrier/sockets[0]/node", "carrier/sockets[1]/node"];
    let built_ports =
        boards.map(|board| success(computwin(root, &["ports", "built.graph", board])));

    let design = staged.join("design.v");
    let broken = fs::read_to_string(&design)
        .unwrap()
        .replace(".b(node_rx[i])", ".b(node_rx[1-i])");
    fs::write(design, broken).unwrap();
    let report = computwin(root, &["validate", "source/design.json"]);
    assert!(!report.status.success());
    let diagnostic = format!(
        "{}{}",
        String::from_utf8_lossy(&report.stdout),
        String::from_utf8_lossy(&report.stderr)
    );
    assert!(
        diagnostic.contains("RT_REACHABILITY_TERMINALS: hop domain domain:to_node_0")
            && diagnostic
                .contains("carrier/host/tx0 -> carrier/sockets[0]/node/D7 are unreachable"),
        "{diagnostic}"
    );
    fs::remove_dir_all(staged).unwrap();

    fs::rename(root.join("built.graph"), root.join("sealed.graph")).unwrap();
    assert!(root.join("sealed.graph/model.sqlite").is_file());
    assert!(root.join("sealed.graph/trust/model.sqlite.json").is_file());
    success(computwin(
        root,
        &["validate", "sealed.graph", "--require-checked"],
    ));
    let validation = |input| {
        let report = success(computwin(
            root,
            &["validate", input, "--require-checked", "--format", "json"],
        ));
        serde_json::from_str::<serde_json::Value>(&report).unwrap()
    };
    let directory = validation("sealed.graph");
    let sqlite = validation("sealed.graph/model.sqlite");
    assert_eq!(directory["authority"], sqlite["authority"]);
    assert_eq!(directory["checks"], sqlite["checks"]);
    assert_eq!(sqlite["passed"], true);

    for (index, board) in boards.into_iter().enumerate() {
        let ports = success(computwin(root, &["ports", "sealed.graph", board]));
        assert_eq!(ports, built_ports[index]);
        assert_eq!(
            success(computwin(
                root,
                &["ports", "sealed.graph/model.sqlite", board]
            )),
            ports
        );
        let expected = [("D6", "uart"), ("D7", "uart"), ("GND", "electrical")]
            .map(|(pin, mode)| format!("  {board}/{pin}  from port {pin}  modes {mode}"));
        assert_eq!(ports.lines().skip(1).collect::<Vec<_>>(), expected);
        let host_tx = format!("carrier/host/tx{index}");
        let board_rx = format!("{board}/D7");
        let trace = success(computwin(
            root,
            &[
                "trace",
                "sealed.graph",
                "--from",
                &host_tx,
                "--to",
                &board_rx,
                "--verbose",
            ],
        ));
        assert!(
            trace.contains(&format!(
                "conductor=sockets[{index}]/rx_trace medium=uart length=unknown"
            )),
            "{trace}"
        );
    }
    let trace_args = [
        "trace",
        "sealed.graph",
        "--from",
        "carrier/host/tx0",
        "--to",
        "carrier/sockets[1]/node/D7",
    ];
    let other_channel = computwin(root, &trace_args);
    assert!(!other_channel.status.success());
    assert!(String::from_utf8_lossy(&other_channel.stderr).contains("no path between"));

    let companion = root.join("sealed.graph/meta.json");
    assert!(
        !companion.exists(),
        "the UART trace reopens the normalized model"
    );
    fs::write(&companion, "invalid companion").unwrap();
    let corrupt = computwin(root, &trace_args);
    assert!(!corrupt.status.success());
    assert!(String::from_utf8_lossy(&corrupt.stderr)
        .contains("a graph is beside a model whose seal records none"));
    fs::remove_file(companion).unwrap();
    let from_seal = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .current_dir(root)
        .args(trace_args)
        .env("COMPUTWIN_YOSYS", root.join("disabled-yosys"))
        .output()
        .unwrap();
    assert!(!from_seal.status.success());
    assert_eq!(from_seal.stderr, other_channel.stderr);
}
