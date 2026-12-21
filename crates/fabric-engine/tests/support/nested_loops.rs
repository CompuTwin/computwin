//! RT-ARCH-1017: the nested generate-loop design every per-placement profile uses.
//!
//! `design` places `mids` cells of `mid`, each of which places `pods` cells of `pod`; a pod is one
//! switch (`rt_leaf16`), one server and one fiber cable, so the design has `mids * (1 + pods * 4)`
//! flat instances while its block tree holds three types. `stage` writes it into a temporary
//! directory over the illustrative device library, with the pod's reachability domain (so the
//! design rows compose) and, when asked, one clause on the set of every switch that gives each
//! the `spine` tier. The shell twin is `gen` in `/tmp/rt814-briefs/c3b-profile-pod.sh`.
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The design in a new temporary directory; the returned path is its `design.v`.
pub fn stage(mids: usize, pods: usize, with_tier_clause: bool) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let hdl = format!(
        r#"
module pod;
    wire [15:0] p; wire n;
    rt_leaf16 leaf(.p(p));
    rt_server s(.uplink(n));
    rt_fiber #(.LENGTH_MM(1000)) cable(.a(n),.b(p[0]));
endmodule
module mid;
    genvar j;
    generate for (j = 0; j < {pods}; j = j + 1) begin : pods
        pod p();
    end endgenerate
endmodule
module design;
    genvar i;
    generate for (i = 0; i < {mids}; i = i + 1) begin : mids
        mid m();
    end endgenerate
endmodule
"#
    );
    let tier = if with_tier_clause {
        "set_property RT_SWITCH_TIER spine [get_cells -regexp {^mids\\[[0-9]+\\]/m/pods\\[[0-9]+\\]/p/leaf$}]\n"
    } else {
        ""
    };
    let tcl = format!(
        "{tier}current_block pod {{\n\
             create_network_domain fabric\n\
             set_property RT_REACHABILITY_TERMINALS [get_pins {{s/uplink}}] [get_domains fabric]\n\
         }}\n"
    );
    std::fs::write(dir.path().join("design.v"), hdl).unwrap();
    std::fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
    std::fs::create_dir(dir.path().join("lib")).unwrap();
    for (from, to) in [
        ("libraries/devices/fabric.v", "lib/fabric.v"),
        ("libraries/topologies/leaf_spine.v", "lib/leaf_spine.v"),
        ("specifications/illustrative.json", "illustrative.json"),
    ] {
        std::fs::copy(repo().join(from), dir.path().join(to)).unwrap();
    }
    let manifest = serde_json::json!({
        "format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
        "library_dirs": ["lib"], "specifications": ["illustrative.json"],
        "constraints": ["constraints.tcl"], "parameters": {}, "parameter_domains": {},
        "objectives": []
    });
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    let entry = dir.path().join("design.v");
    (dir, entry)
}
