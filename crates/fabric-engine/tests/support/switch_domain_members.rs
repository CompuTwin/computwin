use serde_json::{json, Value};
use std::{fs, path::Path};

pub fn switch_domain_members(repo: &Path, width: u32, partial: bool) -> tempfile::TempDir {
    let source = repo.join("examples/designs/lane-shuffle-800g");
    let project = tempfile::tempdir().unwrap();
    let target = project.path();
    for name in ["design.v", "components.v"] {
        fs::copy(source.join(name), target.join(name)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
    let spec = manifest["specifications"][0].as_str().unwrap();
    fs::copy(source.join(spec), target.join("specifications.json")).unwrap();
    manifest["specifications"] = json!(["specifications.json"]);
    fs::write(
        target.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let tcl = fs::read_to_string(source.join("constraints.tcl")).unwrap();
    let declaration = "    create_network_domain fabric";
    let member_set = format!(
        r"    lappend pins {{*}}[get_pins -regexp {{^leaves\[[0-{}]\]/leaf/down\[0\]$}}]",
        width - 1
    );
    // This check compares the existence of named terminals, separately from
    // assessing path-length bounds on the additional requested pairs.
    let mut tcl = tcl
        .lines()
        .filter(|line| !line.contains("RT_MAX_HOP_COUNT") && !line.contains("RT_MAX_LATENCY_PS"))
        .collect::<Vec<_>>()
        .join("\n")
        .replace(declaration, &format!("{member_set}\n{declaration}"));
    if partial {
        // Leave one real leaf downlink unoccupied and remove its host.
        // The other placements still have precisely the same leaf type.
        let hdl = fs::read_to_string(target.join("design.v")).unwrap();
        let pair = "wire nic;
                ls8_computer node(.nic(nic));
                ls8_fiber #(.LENGTH_MM(3000)) fiber(.a(nic),.b(down[d]));";
        assert_eq!(hdl.matches(pair).count(), 1);
        fs::write(
            target.join("design.v"),
            hdl.replace(
                pair,
                &format!(
                    "if (l != 7 || d != 0) begin:present
{pair}
end"
                ),
            ),
        )
        .unwrap();
        let membership =
            "lappend pins {*}[get_pins [format {leaves[%d]/hosts[%d]/node/nic} $l $d]]";
        assert_eq!(tcl.matches(membership).count(), 1);
        let placed = membership.replace("/node/nic", "/present/node/nic");
        tcl = tcl
            .replace(
                membership,
                &format!("if {{$l != 7 || $d != 0}} {{{placed}}}"),
            )
            .lines()
            .filter(|line| {
                !line.contains("RT_BANDWIDTH_") && !line.contains("RT_MAX_OVERSUBSCRIPTION")
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    fs::write(target.join("constraints.tcl"), tcl).unwrap();
    project
}
