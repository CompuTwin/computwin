#![cfg(feature = "verilog")]
//! RT-ARCH-814 step 7b: the source oracle of the full 2GW over the term model, with no expansion.
//!
//! The oracle is `support/hyperscale_2gw_terms.rs` (`assert_source`): every count by formula, every
//! node lane (or the node lanes of one placement of the row term, by type purity), every
//! leaf-to-spine pair, against the closed form of `support/hyperscale_closed_form.rs`. Nothing is
//! expanded; the term model is lowered, never the flat one. Piece 7z calls the same oracle on the
//! completed production build (`hyperscale_2gw_full_scale_matches_its_source`).
#[path = "support/hyperscale_closed_form.rs"]
mod closed_form;
#[path = "support/isolated.rs"]
mod isolated;
#[path = "support/hyperscale_2gw_terms.rs"]
mod terms_2gw;

use closed_form::Cfg;
use fabric_engine::build::{constraints::Whole, skeleton::Skeleton, wiring::Locator};
use terms_2gw::*;

const fn cfg(
    halls: usize,
    floors: usize,
    spine_halls: usize,
    rows: usize,
    racks: usize,
    floor_scope: usize,
    spine_faces: usize,
) -> Cfg {
    Cfg {
        halls,
        floors,
        spine_halls,
        rows,
        racks,
        floor_scope,
        spine_faces,
    }
}

fn print_report(label: &str, report: &SourceReport) {
    eprintln!(
        "hyperscale_2gw_source_terms {label}: walk={:?} node_lanes_walked={} up_lanes_sampled={} up_pairs={} flat_classes={} link_shapes={} steps={:?} peaks_mib={:?}",
        report.walk,
        report.node_lanes_walked,
        report.up_lanes_sampled,
        report.up_pairs,
        report.flat_classes,
        report.link_shapes,
        report.seconds,
        report.peaks
    );
}

/// The full 2GW is checked against its source on the term model of the completed production
/// build, once, by `hyperscale_2gw_full_scale_matches_its_source` in
/// `verilog_hyperscale_source.rs` (RT-ARCH-814 step 7z): the full oracle runs once in the suite.

/// Reduced forms the flat build can also do: two floors with two spine halls, the covering of 4
/// cells (a round robin of spines) and an odd count of 9 faces per panel pair.
const REDUCED: [Cfg; 3] = [
    cfg(2, 2, 2, 2, 2, 0, 128),
    cfg(8, 2, 2, 2, 2, 0, 4),
    cfg(2, 1, 1, 2, 6, 0, 128),
];

/// The oracle on the term model of each reduced build, every lane; and the lanes the term model
/// gives equal the lanes of the flat build, so the term functions are as trustworthy as the flat
/// build they replace.
#[test]
fn reduced_2gw_term_models_equal_their_source() {
    for cfg in REDUCED {
        let dir = stage_2gw_cfg(cfg);
        let (nodes, ups) = lowered(dir.path(), |cx, model, _| {
            let report = check_source(cx, model, &cfg, Walk::Every)
                .unwrap_or_else(|why| panic!("{cfg:?}: {why}"));
            print_report(&format!("{cfg:?}"), &report);
            assert_eq!(report.node_lanes_walked, cfg.node_lanes() as u128);
            assert_eq!(walk_for(&cfg), Walk::Every);
            assert!(
                !cx.counters().contains_key("Skeleton"),
                "S10 must compare the component edges without retaining a complete skeleton"
            );
            let source = fabric_engine::build::routes::ModelSource::new(model, cx);
            let locator = Locator::new(cx);
            // Every node lane and every uplink lane, read from the term model.
            let mut nodes = Vec::new();
            for want in closed_form::expected_node_lanes(&cfg) {
                nodes.push(node_lane_at(&source, &locator, &cfg, &want).unwrap());
            }
            nodes.sort();
            let mut ups = Vec::new();
            for hall in 0..cfg.halls {
                for row in 0..cfg.rows {
                    for plane in 0..closed_form::PLANES {
                        for t in 0..cfg.d() {
                            for z in 0..4 {
                                ups.push(
                                    up_lane_at(&cfg, &source, &locator, hall, row, plane, t, z)
                                        .unwrap(),
                                );
                            }
                        }
                    }
                }
            }
            ups.sort();
            let pairs = up_pairs(cx, &cfg);
            let full_edges = cx.get::<Skeleton>(Whole).unwrap();
            let unsupported = Skeleton::visit_component_edges(
                cx,
                |count| {
                    assert_eq!(count, full_edges.components.len());
                    Ok(())
                },
                |view| {
                    let component = full_edges
                        .components
                        .iter()
                        .find(|component| component.key == view.key)
                        .unwrap();
                    assert_eq!(view.hubs, component.hubs);
                    assert!(view.rows().eq(component
                        .edges
                        .iter()
                        .cloned()
                        .zip(component.edge_chains.iter().copied())));
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(unsupported, full_edges.unsupported);
            assert_eq!(pairs, pairs_of_lanes(&cfg, &ups), "{cfg:?}: skeleton pairs");
            assert_eq!(pairs, expected_up_pairs(&cfg), "{cfg:?}: expected pairs");
            let mut by_plane = expected_up_pairs_of_plane(&cfg, 0);
            for plane in 1..closed_form::PLANES {
                by_plane.extend(expected_up_pairs_of_plane(&cfg, plane));
            }
            assert_eq!(by_plane, expected_up_pairs(&cfg), "{cfg:?}: pairs by plane");
            (nodes, ups)
        });
        let archive = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            &dir.path().join("design.v"),
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap();
        let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let expanded = fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        assert_eq!(
            closed_form::node_lanes(&cfg, &expanded),
            nodes,
            "{cfg:?}: node lanes, expanded and term"
        );
        assert_eq!(
            closed_form::up_lanes(&cfg, &expanded),
            ups,
            "{cfg:?}: uplink lanes, expanded and term"
        );
        assert_eq!(nodes.len(), cfg.node_lanes());
        assert_eq!(ups.len(), cfg.uplink_lanes());
        // The pairs of the expanded model, from its connections, are the skeleton's.
        let flat_pairs = pairs_of_lanes(&cfg, &closed_form::up_lanes(&cfg, &expanded));
        assert_eq!(flat_pairs, expected_up_pairs(&cfg), "{cfg:?}: flat pairs");
    }
}

// ---------------------------------------------------------------------------------------------
// S12: negative controls

fn once(text: String, old: &str, new: &str) -> String {
    assert_eq!(
        text.matches(old).count(),
        1,
        "the edit {old:?} must match once"
    );
    text.replace(old, new)
}

/// One wrong 2GW: an edit of the sources that builds, and the steps of the oracle that must reject
/// it, each run alone.
struct Wrong {
    name: &'static str,
    edit: fn(&str, String) -> String,
    steps: &'static [&'static str],
}

const WRONG: &[Wrong] = &[
    Wrong {
        name: "a plain module placed once in every row",
        edit: |file, text| match file {
            "design.v" => {
                let text = once(
                    text,
                    "module hs_row #(parameter RACKS=10,TRUNK_MM=15000,PATCH_MM=1500,D=RACKS*9/2)(inout wire [32*D*4-1:0] up);\n",
                    "module hs_row #(parameter RACKS=10,TRUNK_MM=15000,PATCH_MM=1500,D=RACKS*9/2)(inout wire [32*D*4-1:0] up);\n    hs_plain junk();\n",
                );
                format!("{text}\nmodule hs_plain; endmodule\n")
            }
            _ => text,
        },
        steps: &["S2", "S3"],
    },
    Wrong {
        name: "the node trunk connector cables are 16 m, not 15 m",
        edit: |file, text| match file {
            "design.v" => once(
                text,
                "module hs_row #(parameter RACKS=10,TRUNK_MM=15000,",
                "module hs_row #(parameter RACKS=10,TRUNK_MM=16000,",
            ),
            _ => text,
        },
        steps: &["S4", "S7"],
    },
    Wrong {
        name: "plane 31 has no domain anywhere",
        edit: |file, text| match file {
            "constraints.tcl" => {
                assert!(text.matches("{$P<32}").count() >= 4);
                text.replace("{$P<32}", "{$P<31}")
            }
            _ => text,
        },
        steps: &["S8", "S10"],
    },
    Wrong {
        name: "the node racks of a row stand at a pitch of 700 mm, not 600 mm",
        edit: |file, text| match file {
            "constraints.tcl" => once(
                text,
                "RT_POSITION_MM [list [expr {$k*600}] 0 0]",
                "RT_POSITION_MM [list [expr {$k*700}] 0 0]",
            ),
            _ => text,
        },
        steps: &["S5"],
    },
    Wrong {
        name: "the NVLink switch trays of a node rack are given no rack unit",
        edit: |file, text| match file {
            "constraints.tcl" => once(
                text,
                "set_property RT_RACK_U [expr {19+$s}] [get_cells [format {switches[%d]/unit} $s]]",
                "# no rack unit",
            ),
            _ => text,
        },
        steps: &["S5"],
    },
    Wrong {
        name: "one node of a rack of every row is left out of the domain of plane 5",
        edit: |file, text| {
            match file {
            "constraints.tcl" => once(
                text,
                "for {set n 0} {$n<18} {incr n} {\n                set i [expr {(2*($r%2)+$n)%4}]",
                "for {set n 0} {$n<18-($P==5&&$r==0)} {incr n} {\n                set i [expr {(2*($r%2)+$n)%4}]",
            ),
            _ => text,
        }
        },
        steps: &["S8", "S9"],
    },
    Wrong {
        name: "the domains of the planes list the next lane of each node",
        edit: |file, text| match file {
            "constraints.tcl" => once(
                text,
                "set y [expr {($o-$i+4)%4}]",
                "set y [expr {($o-$i+5)%4}]",
            ),
            _ => text,
        },
        steps: &["S9"],
    },
    Wrong {
        name: "the domain of plane 5 also lists the next lane of every node",
        edit: |file, text| {
            match file {
            "constraints.tcl" => once(
                text,
                "lappend pins {*}[get_pins [format {node_racks[%d]/rack/computers[%d]/unit/nic[%d]} $r $n [expr {4*$p+$y}]]]",
                "lappend pins {*}[get_pins [format {node_racks[%d]/rack/computers[%d]/unit/nic[%d]} $r $n [expr {4*$p+$y}]]]\n                if {$P==5} {lappend pins {*}[get_pins [format {node_racks[%d]/rack/computers[%d]/unit/nic[%d]} $r $n [expr {4*$p+($y+1)%4}]]]}",
            ),
            _ => text,
        }
        },
        steps: &["S8", "S9"],
    },
    Wrong {
        name: "the leg patch cables of every panel module leave one position late",
        edit: |file, text| match file {
            "design.v" => once(
                text,
                ".b(down[(o*9+m)*4+:4])",
                ".b(down[(o*9+(m+1)%9)*4+:4])",
            ),
            _ => text,
        },
        steps: &["S9"],
    },
    Wrong {
        name: "the shuffle module of a panel maps its last two lanes the other way",
        edit: |file, text| match file {
            "specifications.json" => {
                let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
                let component = value["components"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|c| c["id"] == "hyperscale.shuffle4.v1")
                    .unwrap();
                let map = component["panel"]["wiring"]["mapping"]
                    .as_array_mut()
                    .unwrap();
                map.swap(14, 15);
                serde_json::to_string_pretty(&value).unwrap()
            }
            _ => text,
        },
        steps: &["S9"],
    },
    // The pairs of a leaf and a spine are blind to this one (the two lanes of a trunk end on one
    // spine whichever of the two trunks of the part they take), so only the lane paths see it.
    Wrong {
        name: "the two trunks of every row-end part are swapped",
        edit: |file, text| match file {
            "design.v" => once(text, "far[s*8+o*4+:4]", "far[s*8+(1-o)*4+:4]"),
            _ => text,
        },
        steps: &["S11"],
    },
    Wrong {
        name: "the trunks of every two neighbouring row-end parts are swapped",
        edit: |file, text| match file {
            "design.v" => once(text, "far[s*8+o*4+:4]", "far[(s^1)*8+o*4+:4]"),
            _ => text,
        },
        steps: &["S10", "S11"],
    },
];

/// The oracle rejects each wrong 2GW, each step that must reject it on its own, and the whole
/// oracle too; the same steps accept the right design at the same size.
#[test]
fn a_wrong_2gw_is_rejected_by_the_term_oracle() {
    // The size: two halls on two floors, two rows of two racks (D = 9), the cheapest form that has
    // every part of the design (the full forms are `reduced_2gw_term_models_equal_their_source`).
    let size = REDUCED[0];
    let all = ["S2", "S3", "S4", "S5", "S6", "S7", "S8", "S9", "S10", "S11"];
    // The right design: every step accepts it, one at a time.
    lowered(stage_2gw_cfg(size).path(), |cx, model, _| {
        for step in all {
            check_steps(cx, model, &size, Walk::Every, &[step])
                .unwrap_or_else(|why| panic!("the right design fails {step}: {why}"));
        }
    });
    let mut rejected: std::collections::BTreeSet<&str> = Default::default();
    for wrong in WRONG {
        let dir = stage_2gw_edited(size, wrong.edit);
        lowered(dir.path(), |cx, model, _| {
            for step in wrong.steps {
                match check_steps(cx, model, &size, Walk::Every, &[step]) {
                    Ok(_) => panic!("{step} accepts a 2GW in which {}", wrong.name),
                    Err(why) => {
                        assert!(
                            why.starts_with(step),
                            "{step} on {}: the error names another step: {why}",
                            wrong.name
                        );
                        eprintln!("S12 {step} rejects {:?}: {why:.160}", wrong.name);
                        rejected.insert(step);
                    }
                }
            }
            assert!(
                check_source(cx, model, &size, Walk::Every).is_err(),
                "the whole oracle accepts a 2GW in which {}",
                wrong.name
            );
        });
    }
    // S1: the fixture has no parameter; a staged design with dimensions has them.
    check_no_parameters(&fixture_dir()).unwrap();
    let staged = stage_2gw_cfg(size);
    let why = check_no_parameters(staged.path()).unwrap_err();
    assert!(why.starts_with("S1"), "{why}");
    rejected.insert("S1");
    // S6: the source states one more hall than the design has racks for (a design with an NVLink
    // incidence or a chip left out is refused by the build itself: a required port is unconnected).
    lowered(stage_2gw_cfg(size).path(), |cx, model, _| {
        let bigger = Cfg {
            halls: size.halls * 2,
            ..size
        };
        let why = check_steps(cx, model, &bigger, Walk::Every, &["S6"]).unwrap_err();
        assert!(why.starts_with("S6 NVLink chips"), "{why}");
        eprintln!("S12 S6 rejects a design with half the racks of its source: {why:.160}");
    });
    rejected.insert("S6");
    // S9's second form: the row term is placed once per row of every hall; with the dimensions of
    // a design of twice the rows the count is wrong.
    lowered(stage_2gw_cfg(size).path(), |cx, model, _| {
        let taller = Cfg {
            rows: size.rows * 2,
            ..size
        };
        let why = check_steps(cx, model, &taller, Walk::OneRow, &["S9"]).unwrap_err();
        assert!(why.starts_with("S9 placements of the row term"), "{why}");
        // And on the right dimensions the walk of one row passes.
        check_steps(cx, model, &size, Walk::OneRow, &["S9"]).unwrap();
    });
    // Every step of the oracle has been shown to reject a wrong design.
    let expected: std::collections::BTreeSet<&str> = ["S1"].into_iter().chain(all).collect();
    assert_eq!(rejected, expected);
}
