//! Small authored shapes shared by the independent root and public analyzer laws.
use fabric_engine::build::expand;
use fabric_model::normalized::Model;
use std::{fs, path::Path};

#[derive(Clone, Copy, Debug)]
pub enum Layout {
    Single,
    Repeated,
    Exceptional,
    SharedParents,
}

pub const LAYOUTS: [Layout; 4] = [
    Layout::Single,
    Layout::Repeated,
    Layout::Exceptional,
    Layout::SharedParents,
];

impl Layout {
    pub fn pods(self) -> Vec<String> {
        match self {
            Self::Single => vec!["site/pod".to_owned()],
            Self::Repeated | Self::Exceptional => (0..4)
                .map(|index| format!("site/pods[{index}]/pod"))
                .collect(),
            Self::SharedParents => ["east", "west"]
                .into_iter()
                .flat_map(|side| (0..2).map(move |index| format!("site/{side}/pods[{index}]/pod")))
                .collect(),
        }
    }

    pub fn unplaced(self) -> Option<String> {
        match self {
            Self::Exceptional => Some("site/pods[2]/pod/rack/peer".to_owned()),
            Self::SharedParents => Some("site/west/pods[1]/pod/rack/peer".to_owned()),
            _ => None,
        }
    }
}

pub fn stage(repo: &Path, layout: Layout) -> tempfile::TempDir {
    stage_pods(repo, layout, 4)
}

pub fn stage_repeated_pods(repo: &Path, repeated_pods: usize) -> tempfile::TempDir {
    stage_pods(repo, Layout::Repeated, repeated_pods)
}

fn stage_pods(repo: &Path, layout: Layout, repeated_pods: usize) -> tempfile::TempDir {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::create_dir(root.join("lib")).unwrap();
    fs::copy(
        repo.join("libraries/devices/fabric.v"),
        root.join("lib/fabric.v"),
    )
    .unwrap();
    fs::copy(
        repo.join("libraries/topologies/leaf_spine.v"),
        root.join("lib/leaf_spine.v"),
    )
    .unwrap();
    fs::copy(
        repo.join("specifications/illustrative.json"),
        root.join("illustrative.json"),
    )
    .unwrap();
    fs::copy(
        repo.join("specifications/configured/cutsheet-sample-infer.json"),
        root.join("site.json"),
    )
    .unwrap();
    let repeated_cells = format!("genvar i; generate for (i=0;i<{repeated_pods};i=i+1) begin: pods pod pod(); end endgenerate");
    let site_cells = match layout {
        Layout::Single => "pod pod();",
        Layout::Repeated | Layout::Exceptional => &repeated_cells,
        Layout::SharedParents => "east_side east(); west_side west();",
    };
    fs::write(
        root.join("design.v"),
        format!(
            r#"
(* rt_spec = "illustrative.rack42.v1" *)
module rack_block;
    wire a,b;
    wire [15:0] p;
    rt_server host(.uplink(a));
    rt_server peer(.uplink(b));
    rt_leaf16 leaf(.p(p));
    rt_fiber #(.LENGTH_MM(1000)) host_wire(.a(a),.b(p[0]));
    rt_fiber #(.LENGTH_MM(2000)) peer_wire(.a(b),.b(p[1]));
endmodule
module pod;
    rack_block rack();
endmodule
module east_side;
    genvar i;
    generate for (i=0;i<2;i=i+1) begin: pods pod pod(); end endgenerate
endmodule
module west_side;
    genvar i;
    generate for (i=0;i<2;i=i+1) begin: pods pod pod(); end endgenerate
endmodule
(* rt_spec = "configured.cutsheet_infer.datacenter.v1" *)
module site_block;
    {site_cells}
endmodule
module design; site_block site(); endmodule
"#
        ),
    )
    .unwrap();
    let mut constraints = r#"
current_block rack_block {
    create_network_domain local
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins host/uplink] [get_pins peer/uplink]] [get_domains local]
}
"#
    .to_owned();
    let unplaced = layout.unplaced();
    let pods = match layout {
        Layout::Repeated | Layout::Exceptional => (0..repeated_pods)
            .map(|i| format!("site/pods[{i}]/pod"))
            .collect(),
        _ => layout.pods(),
    };
    for pod in pods {
        for (device, rack_u) in [("host", 1), ("peer", 6), ("leaf", 12)] {
            let name = format!("{pod}/rack/{device}");
            if unplaced.as_ref() != Some(&name) {
                constraints.push_str(&format!(
                    "set_property RT_RACK_U {rack_u} [get_cells {{{name}}}]\n"
                ));
            }
        }
    }
    fs::write(root.join("constraints.tcl"), constraints).unwrap();
    fs::write(
        root.join("design.json"),
        r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],
        "library_dirs":["lib"],"specifications":["illustrative.json","site.json"],
        "constraints":["constraints.tcl"],"parameters":{},"parameter_domains":{},"objectives":[]}"#,
    )
    .unwrap();
    project
}

/// This counts explicit whole-model placement listing calls. A zero result
/// says nothing about loops over individual child cells or bounded witnesses.
pub fn without_placement_listing<T>(query: impl FnOnce() -> T) -> Result<T, usize> {
    let before = expand::placement_listings();
    let answer = query();
    match expand::placement_listings() - before {
        0 => Ok(answer),
        listed => Err(listed),
    }
}

pub fn calibrate_placement_listing(model: &Model) {
    assert!(
        model.placements.is_empty(),
        "the normalized producer only counts placements"
    );
    assert_eq!(
        without_placement_listing(|| {
            let listed = expand::with_placements(model, model).unwrap();
            assert!(listed.placements.len() > 1);
        }),
        Err(1),
        "the guard must reject one deliberate whole-model listing"
    );
}

pub fn assert_shared_child(model: &Model) {
    let child_terms: Vec<_> = ["east_side", "west_side"]
        .into_iter()
        .map(|label| {
            let term = model
                .terms
                .iter()
                .find_map(|(&term, spec)| (spec.label == label).then_some(term))
                .unwrap_or_else(|| panic!("missing parent {label}"));
            let cells = &model.cells[&term];
            assert_eq!(cells.len(), 2);
            assert_eq!(cells[0].child, cells[1].child);
            cells[0].child
        })
        .collect();
    assert_eq!(child_terms[0], child_terms[1]);
    assert_eq!(model.terms[&child_terms[0]].label, "pod");
    assert_eq!(model.placement_counts[&child_terms[0]], 4);
}
