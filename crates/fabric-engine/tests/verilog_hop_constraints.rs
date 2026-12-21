#![cfg(feature = "verilog")]
use crate::phys::{self, PhysicalTestBuild};
use serde_json::{json, Value};

mod chain_law {
    use fabric_engine::term_graph::local_graph::LocalGraphs;
    use fabric_engine::term_graph::physical_hops::{Distances, Terminal};
    use fabric_engine::verilog_hops::flat_hop_graph;
    use fabric_model::FabricDef;
    use std::cmp::Reverse;
    use std::collections::{BTreeMap, BTreeSet, BinaryHeap, VecDeque};

    type Adj = BTreeMap<String, BTreeSet<String>>;
    type Chains = BTreeSet<Vec<String>>;

    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct PhysicalChains {
        pub domains: usize,
        pub hub_member: usize,
        pub own_hub_port: usize,
        pub member_member: usize,
        pub pairs: usize,
        pub unreachable: usize,
        pub tied: usize,
    }

    pub fn check(
        graph: &LocalGraphs,
        flat: &FabricDef,
        domains: &BTreeMap<String, Vec<String>>,
    ) -> Result<PhysicalChains, String> {
        let flat =
            flat_hop_graph(flat).map_err(|error| format!("independent hop graph: {error:#}"))?;
        let mut reference: Adj = flat
            .paths
            .iter()
            .map(|name| (name.clone(), BTreeSet::new()))
            .collect();
        if reference.len() != flat.paths.len() {
            return Err("the independent graph repeats a vertex name".into());
        }
        for (from, to) in flat.edges {
            let a = &flat.paths[from as usize];
            let b = &flat.paths[to as usize];
            reference.get_mut(a).unwrap().insert(b.clone());
            reference.get_mut(b).unwrap().insert(a.clone());
        }
        let mut typed = Distances::new(graph);
        let mut counts = PhysicalChains::default();
        for (key, members) in domains {
            let seeds: Vec<_> = members
                .iter()
                .map(|name| {
                    if !reference.contains_key(name) {
                        return Err(format!("{key}: independent member {name} does not resolve"));
                    }
                    let (path, _, vertex) = graph
                        .resolve_terminal(name)
                        .ok_or_else(|| format!("{key}: stored member {name} does not resolve"))?;
                    Ok(Terminal { path, vertex })
                })
                .collect::<Result<_, String>>()?;
            let selected: BTreeSet<_> = members.iter().cloned().collect();
            let flat_chains = contract(&reference, &selected);
            let stored = describe(&typed, &seeds)?;
            let got = contract(&stored, &selected);
            if flat_chains != got {
                return Err(format!(
                    "{key}: missing physical chain {:?}; unexpected physical chain {:?}",
                    flat_chains.difference(&got).next(),
                    got.difference(&flat_chains).next()
                ));
            }

            let mut contracted = BTreeMap::<&str, Vec<(&str, u32)>>::new();
            for chain in &flat_chains {
                let a = chain.first().unwrap().as_str();
                let b = chain.last().unwrap().as_str();
                let hops = u32::try_from(chain.len() - 1).unwrap();
                contracted.entry(a).or_default().push((b, hops));
                contracted.entry(b).or_default().push((a, hops));
                match (selected.contains(a), selected.contains(b)) {
                    (true, true) => counts.member_member += 1,
                    (true, false) if hub(&reference, b) => {
                        counts.hub_member += 1;
                        counts.own_hub_port += usize::from(hops == 1 && owns_port(b, a));
                    }
                    (false, true) if hub(&reference, a) => {
                        counts.hub_member += 1;
                        counts.own_hub_port += usize::from(hops == 1 && owns_port(a, b));
                    }
                    _ => {}
                }
            }
            for (i, member) in members.iter().enumerate() {
                let expanded = unweighted_distances(&reference, member);
                let reduced = weighted_distances(&contracted, member);
                for (j, peer) in members.iter().enumerate() {
                    let expected = expanded.get(peer.as_str()).copied();
                    let got = typed.distance(&seeds[i], &seeds[j]);
                    if got != expected.map(|(distance, _)| distance)
                        || reduced.get(peer.as_str()).copied() != expected
                    {
                        return Err(format!(
                            "{key}: {member} -> {peer}: independent {expected:?}, contraction {:?}, saved {got:?}",
                            reduced.get(peer.as_str())
                        ));
                    }
                    counts.pairs += 1;
                    counts.unreachable += usize::from(expected.is_none());
                    counts.tied += usize::from(expected.is_some_and(|(_, paths)| paths > 1));
                }
            }
            counts.domains += 1;
        }
        Ok(counts)
    }

    fn describe(typed: &Distances<'_>, members: &[Terminal]) -> Result<Adj, String> {
        let mut reached = BTreeSet::new();
        let mut queue: VecDeque<_> = members.iter().cloned().collect();
        let mut out = Adj::new();
        while let Some(at) = queue.pop_front() {
            if !reached.insert(at.clone()) {
                continue;
            }
            let name = typed
                .name(&at)
                .ok_or_else(|| format!("unnamed physical vertex {at:?}"))?;
            let mut neighbors = BTreeSet::new();
            for next in typed.neighbors(&at) {
                neighbors.insert(typed.name(&next.terminal).ok_or_else(|| {
                    format!("unnamed physical neighbor of {name}: {:?}", next.terminal)
                })?);
                queue.push_back(next.terminal);
            }
            if out.insert(name.clone(), neighbors).is_some() {
                return Err(format!("duplicate physical vertex name {name}"));
            }
        }
        Ok(out)
    }

    fn hub(adj: &Adj, vertex: &str) -> bool {
        vertex.ends_with("#crossbar") && adj[vertex].len() >= 2
    }

    fn owns_port(hub: &str, terminal: &str) -> bool {
        terminal
            .rsplit_once('/')
            .is_some_and(|(part, _)| hub.strip_suffix("#crossbar") == Some(part))
    }

    fn contract(adj: &Adj, members: &BTreeSet<String>) -> Chains {
        let stop = |v: &str| members.contains(v) || hub(adj, v) || adj[v].len() != 2;
        let mut seen = members.clone();
        let mut queue: VecDeque<_> = members.iter().cloned().collect();
        let mut out = Chains::new();
        while let Some(at) = queue.pop_front() {
            for neighbor in &adj[&at] {
                let mut path = vec![at.clone(), neighbor.clone()];
                let mut from = &at;
                let mut here = neighbor;
                while !stop(here) {
                    let next = adj[here].iter().find(|next| *next != from).unwrap();
                    path.push(next.clone());
                    from = here;
                    here = next;
                }
                if seen.insert(here.clone()) {
                    queue.push_back(here.clone());
                }
                let reverse: Vec<_> = path.iter().cloned().rev().collect();
                out.insert(path.min(reverse));
            }
        }
        out
    }

    fn unweighted_distances<'a>(adj: &'a Adj, from: &'a str) -> BTreeMap<&'a str, (u32, u8)> {
        let mut distances = BTreeMap::from([(from, (0, 1u8))]);
        let mut queue = VecDeque::from([from]);
        while let Some(at) = queue.pop_front() {
            let (distance, paths) = distances[at];
            let next_distance = distance + 1;
            for peer in &adj[at] {
                match distances.entry(peer) {
                    std::collections::btree_map::Entry::Vacant(slot) => {
                        slot.insert((next_distance, paths));
                        queue.push_back(peer);
                    }
                    std::collections::btree_map::Entry::Occupied(mut slot)
                        if slot.get().0 == next_distance =>
                    {
                        slot.get_mut().1 = (slot.get().1 + paths).min(2);
                    }
                    _ => {}
                }
            }
        }
        distances
    }

    fn weighted_distances<'a>(
        adj: &BTreeMap<&'a str, Vec<(&'a str, u32)>>,
        from: &'a str,
    ) -> BTreeMap<&'a str, (u32, u8)> {
        let mut distances = BTreeMap::from([(from, (0, 1u8))]);
        let mut queue = BinaryHeap::from([Reverse((0, from))]);
        while let Some(Reverse((distance, at))) = queue.pop() {
            let (held, paths) = distances[at];
            if distance != held {
                continue;
            }
            for &(peer, hops) in adj.get(at).into_iter().flatten() {
                let next = distance + hops;
                if let Some(found) = distances.get_mut(peer) {
                    if next == found.0 {
                        found.1 = (found.1 + paths).min(2);
                    }
                    if next >= found.0 {
                        continue;
                    }
                }
                distances.insert(peer, (next, paths));
                queue.push(Reverse((next, peer)));
            }
        }
        distances
    }
}

fn panels() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/panels");
    for file in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(source.join(file), dir.path().join(file)).unwrap();
    }
    let manifest = dir.path().join("design.json");
    let mut value: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    value["constraints"] = json!(["constraints.tcl"]);
    std::fs::write(manifest, value.to_string()).unwrap();
    let mut script = String::new();
    for i in 0..3 {
        script.push_str(&format!("set_property RT_REACHABILITY_TERMINALS [concat [get_pins {{rack/pairs[{i}]/left/uplink}}] [get_pins {{rack/pairs[{i}]/right/uplink}}]] [get_cells {{rack/pairs[{i}]}}]\nset_property RT_MAX_HOP_COUNT 1 [get_cells {{rack/pairs[{i}]}}]\n"));
    }
    // Generate scopes are structural paths rather than instantiated cells; put
    // each pair inside an ordinary authored module for a real get_cells target.
    let hdl = std::fs::read_to_string(dir.path().join("design.v")).unwrap();
    let start = hdl.find("genvar i;").unwrap();
    let end = hdl[start..].find("end endgenerate").unwrap() + start + "end endgenerate".len();
    let replacement = "genvar i; generate for(i=0;i<3;i=i+1) begin:pairs\n pair unit(.left_port(left_ports[i]),.right_port(right_ports[i]),.af(af[i]),.ab(ab[i]),.bf(bf[i]),.bb(bb[i]));\nend endgenerate";
    let hdl = format!("{}{}{}\nmodule pair(inout wire left_port,right_port,af,ab,bf,bb);\n server left(.uplink(left_port)); server right(.uplink(right_port));\n fiber patch_a(.a(left_port),.b(af)); fiber trunk(.a(ab),.b(bf)); fiber patch_b(.a(bb),.b(right_port));\nendmodule\n", &hdl[..start], replacement, &hdl[end..]);
    std::fs::write(dir.path().join("design.v"), hdl).unwrap();
    for i in 0..3 {
        script = script
            .replace(
                &format!("rack/pairs[{i}]/"),
                &format!("rack/pairs[{i}]/unit/"),
            )
            .replace(
                &format!("{{rack/pairs[{i}]}}"),
                &format!("{{rack/pairs[{i}]/unit}}"),
            );
    }
    std::fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    dir
}
fn compile(dir: &tempfile::TempDir) -> anyhow::Result<PhysicalTestBuild> {
    phys::build(&dir.path().join("design.v"))
}
#[test]
fn passive_segments_and_parallel_strands_are_one_graph_hop_per_domain() {
    let dir = panels();
    let compiled = compile(&dir).expect(
        "three exact domains, each a one-hop connection through three physical cable segments",
    );
    assert_eq!(compiled.fabric.connections.len(), 3);
    assert!(compiled
        .fabric
        .connections
        .iter()
        .all(|c| c.positions == 2 && c.segment_cable_ids.len() == 3));
}

fn switched(max: u32) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    std::fs::write(
        dir.path().join("design.v"),
        r#"
module network;
 wire [15:0] p;
 wire a,b;
 rt_leaf16 leaf(.p(p));
 rt_server left(.uplink(a)); rt_server right(.uplink(b));
 rt_fiber #(.LENGTH_MM(1000)) ca(.a(a),.b(p[0])); rt_fiber #(.LENGTH_MM(1000)) cb(.a(b),.b(p[1]));
endmodule
module design; network net(); endmodule
"#,
    )
    .unwrap();
    std::fs::copy(
        root.join("libraries/devices/fabric.v"),
        dir.path().join("fabric.v"),
    )
    .unwrap();
    std::fs::copy(
        root.join("specifications/illustrative.json"),
        dir.path().join("devices.json"),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("design.json"),
        json!({
            "format":"computwin.design.v1", "top":"design", "sources":["design.v", "fabric.v"],
            "specifications":["devices.json"],
            "constraints":["constraints.tcl"]
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(dir.path().join("constraints.tcl"), format!("set_property RT_REACHABILITY_TERMINALS [concat [get_pins net/left/uplink] [get_pins net/right/uplink]] [get_cells net]\nset_property RT_MAX_HOP_COUNT {max} [get_cells net]\n")).unwrap();
    dir
}
fn edit_script(dir: &tempfile::TempDir, edit: impl FnOnce(String) -> String) {
    let path = dir.path().join("constraints.tcl");
    std::fs::write(&path, edit(std::fs::read_to_string(&path).unwrap())).unwrap();
}

#[test]
fn detached_cell_hop_capture_matches_the_flat_scopes_pins_and_ordered_clauses() {
    use fabric_engine::build::domains::cell_capture::Class;
    use fabric_engine::{model_store, term_graph};
    use fabric_model::optical::ConstraintMode;
    use fabric_verilog::constraints::{ConstraintProperty, ConstraintValue};
    use std::fs;

    for (label, copies) in [
        ("direct", 1),
        ("repeated", 2),
        ("merged", 2),
        ("absolute-members", 2),
        ("mixed", 2),
        ("wiring", 1),
    ] {
        let merged = label == "merged";
        let absolute_members = label == "absolute-members";
        let mixed = label == "mixed";
        let wiring = label == "wiring";
        let source = switched(4);
        let design = source.path().join("design.v");
        if copies > 1 {
            let hdl = fs::read_to_string(&design).unwrap();
            fs::write(
                &design,
                hdl.replace(
                    "module design; network net(); endmodule",
                    "module pod; network net(); endmodule\nmodule design; pod a(); pod b(); endmodule",
                ),
            )
            .unwrap();
            edit_script(&source, |script| {
                if mixed {
                    return format!("{}create_network_domain fabric\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins b/net/left/uplink] [get_pins b/net/right/uplink]] [get_domains fabric]\nset_property RT_MAX_HOP_COUNT 4 [get_domains fabric]\n",script.replace("net", "a/net"));
                }
                if absolute_members {
                    let members = script.lines().next().unwrap();
                    return format!("current_block pod {{\nset_property RT_MAX_HOP_COUNT 4 [get_cells net]\n}}\n{}\n{}\n",
                        members.replace("net", "a/net"), members.replace("net", "b/net"));
                }
                let root = if merged {
                    "set_property RT_MAX_HOP_COUNT 4 [get_cells b/net]\n"
                } else {
                    ""
                };
                format!("current_block pod {{\n{script}}}\n{root}")
            });
        }
        if wiring {
            edit_script(&source, |script| {
                format!("{script}set rule [create_wiring_rule link]\nset_property RT_WIRING_FROM [get_pins net/left/uplink] $rule\nset_property RT_WIRING_TO [get_pins {{net/leaf/p[0]}}] $rule\nset_property RT_WIRING_PATTERN full_bipartite $rule\n")
            });
        }
        let archive = tempfile::tempdir().unwrap();
        let current_dir = archive.path().join("current");
        let built_archive = model_store::physical::build_archive(
            &design,
            &current_dir,
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = archive.path().join("replay");
        let replay_seal = model_store::physical::rebuild_matching(
            &design,
            &replay_dir,
            ConstraintMode::Strict,
            &built_archive.seal,
        )
        .unwrap();
        assert_eq!(replay_seal.sha256, built_archive.seal.sha256, "{label}");
        source.close().unwrap();

        let (_, db) = model_store::physical::open_archive(&current_dir).unwrap();
        let stored = model_store::physical::load_for_graph(&db).unwrap();
        let flat_fabric = stored.fabric().unwrap();
        assert_eq!(flat_fabric.required_reachability_domains.len(), copies);

        let term = if copies == 1 || mixed {
            stored.model.root
        } else {
            let model = &stored.model;
            let cells = model.cells_of(model.root);
            assert_eq!(cells[0].child, cells[1].child);
            cells[0].child
        };
        let mut old = stored.clone();
        old.graph
            .tamper_rows_mut("term_fact")
            .retain(|row| row[1] != term_graph::Val::text("cell_hop_capture"));

        let capture: fabric_engine::build::domains::cell_capture::Capture = serde_json::from_str(
            stored
                .graph
                .term_fact(i64::from(term.0), "cell_hop_capture")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            capture.classes.len(),
            if merged || absolute_members { 2 } else { 1 }
        );
        assert_eq!(
            capture.declarations.len(),
            usize::from(copies > 1 && !mixed)
        );
        for (index, class) in capture.classes.iter().enumerate() {
            let target = match class {
                Class::Absolute { .. } => {
                    if mixed {
                        "a/net"
                    } else {
                        "net"
                    }
                }
                Class::Scoped {
                    declaration,
                    first_placement,
                    instances,
                    effective,
                    ..
                } => {
                    assert_eq!(declaration, "net");
                    assert_eq!(
                        instances,
                        if merged || absolute_members { "1" } else { "2" }
                    );
                    if absolute_members {
                        assert!(capture.declarations["net"].pins.is_empty());
                        assert_eq!(effective.as_ref().unwrap().pins.as_ref().unwrap().len(), 2);
                    } else if let Some(effective) = effective {
                        assert!(merged);
                        assert!(
                            effective.pins.is_none(),
                            "the equal root cap reuses the template bindings"
                        );
                    }
                    if first_placement.canonical() == "b" {
                        "b/net"
                    } else {
                        "a/net"
                    }
                }
            };
            let scope = capture.first_scope(index).unwrap().unwrap();
            assert_eq!(scope.pins.len(), 2);
            assert!(scope.clauses.iter().all(|c| c.target == target));
            assert!(scope.clauses.iter().any(|c| matches!(
                c.value,
                ConstraintValue::PinReferences { ref pins } if pins.len() == 2
            )));
            if merged && target == "b/net" {
                let cap = scope
                    .clauses
                    .iter()
                    .find(|clause| clause.property == ConstraintProperty::MaxHopCount)
                    .unwrap();
                assert_eq!(
                    cap.origins
                        .iter()
                        .map(|origin| origin.line.unwrap())
                        .collect::<Vec<_>>(),
                    [3, 5]
                );
                assert!(
                    cap.scope.is_none(),
                    "the equal root clause remains the effective author"
                );
            }
        }
        let inspect = term_graph::producer_fact(&stored, "hop_constraints")
            .unwrap()
            .unwrap();
        assert_eq!(
            inspect["coverage"],
            if mixed {
                "named_domains_and_cell_scopes"
            } else if wiring {
                "cell_scopes_and_wiring_rules"
            } else {
                "cell_scopes"
            }
        );
        assert_eq!(inspect["cell_scopes"][0]["term"], term.0);
        assert_eq!(
            inspect["cell_scopes"][0]["fact"],
            serde_json::to_value(capture).unwrap()
        );
        if wiring {
            assert!(inspect["wiring_rules"][0]["fact"]["pins"]["net/leaf/p[0]"].is_object());
        }
        assert!(old
            .graph
            .term_fact(i64::from(term.0), "cell_hop_capture")
            .is_none());
        let old = term_graph::producer_fact(&old, "hop_constraints").unwrap();
        if mixed {
            let old = old.unwrap();
            assert_eq!(old["coverage"], "named_domains");
            assert_eq!(old["terms"], inspect["terms"]);
        } else if wiring {
            let old = old.unwrap();
            assert_eq!(old["coverage"], "wiring_rules");
            assert_eq!(old["wiring_rules"], inspect["wiring_rules"]);
        } else {
            assert!(old.is_none());
        }
    }
}

#[test]
fn detached_wiring_rules_keep_the_flat_pin_bindings_clause_order_and_origins() {
    use fabric_engine::build::scoped;
    use fabric_engine::{model_store, term_graph};
    use fabric_model::optical::ConstraintMode;
    use fabric_verilog::constraints::{ConstraintProperty as P, ConstraintValue, ObjectKind};
    use fabric_verilog::{elaborate::Elaborator, project::Project};

    let explicit = r#"set l [get_pins net/left/uplink]
set r [get_pins net/right/uplink]
set p0 [get_pins {net/leaf/p[0]}]
set p1 [get_pins {net/leaf/p[1]}]
set rule [create_wiring_rule explicit]
set_property RT_WIRING_FROM [concat $r $l] $rule
set_property RT_WIRING_TO [concat $p1 $p0] $rule
set_property RT_WIRING_PATTERN explicit $rule
set_property RT_WIRING_PAIRS [concat [list $r $p1] [list $l $p0]] $rule
set_property RT_WIRING_FROM [concat $r $l] $rule
"#;
    let queries = r#"set rule [create_wiring_rule straight]
set_property RT_WIRING_FROM [get_pins -regexp {^net/(left|right)/uplink$}] $rule
set_property RT_WIRING_TO [get_pins -regexp {^net/leaf/p\[(2|10)\]$}] $rule
set_property RT_WIRING_PATTERN one_to_one $rule
set_property RT_WIRING_MAP i $rule
set_property RT_WIRING_SEVERITY error $rule
"#;

    for (with_cell, script) in [(true, explicit), (false, queries)] {
        let source = switched(4);
        let design = source.path().join("design.v");
        if !with_cell {
            let hdl = std::fs::read_to_string(&design).unwrap();
            std::fs::write(
                &design,
                hdl.replace("p[0]", "p[2]").replace("p[1]", "p[10]"),
            )
            .unwrap();
        }
        edit_script(&source, |old| {
            if with_cell {
                old + script
            } else {
                script.to_owned() + &script.replace("straight", "straight_again")
            }
        });
        let project = Project::load(&design).unwrap();
        let blocks = Elaborator::default()
            .elaborate_blocks(&project, &Default::default())
            .unwrap();
        let evaluated = scoped::evaluate(&project, &blocks).unwrap();
        let archive = tempfile::tempdir().unwrap();
        let current_dir = archive.path().join("current");
        let built_archive = model_store::physical::build_archive(
            &design,
            &current_dir,
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = archive.path().join("replay");
        let replay_seal = model_store::physical::rebuild_matching(
            &design,
            &replay_dir,
            ConstraintMode::Strict,
            &built_archive.seal,
        )
        .unwrap();
        assert_eq!(replay_seal.sha256, built_archive.seal.sha256);
        source.close().unwrap();

        let (_, db) = model_store::physical::open_archive(&current_dir).unwrap();
        let current_stored = model_store::physical::load_for_graph(&db).unwrap();
        let term = current_stored.model.root;
        let mut old = current_stored.clone();
        // This fixture has no fixed-port assertions. Before wiring capture,
        // it retained neither the pin bindings nor any wiring-selected HDL ranges.
        let wiring_facts = [
            "wiring_hop_capture",
            "wiring_pin_ranges",
            "fixed_port_alias_ranges",
        ]
        .map(term_graph::Val::text);
        old.graph
            .tamper_rows_mut("term_fact")
            .retain(|row| !wiring_facts.contains(&row[1]));

        let capture: fabric_engine::verilog_wiring::WiringHopCapture = serde_json::from_str(
            current_stored
                .graph
                .term_fact(i64::from(term.0), "wiring_hop_capture")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(capture.rules, evaluated.root.wiring_rules);
        let clauses = &capture.clauses;
        assert!(clauses.iter().all(|clause| clause.scope.is_none()));
        if with_cell {
            let from = clauses
                .iter()
                .find(|clause| clause.property == P::WiringFrom)
                .unwrap();
            assert_eq!(
                from.origins
                    .iter()
                    .map(|origin| origin.line.unwrap())
                    .collect::<Vec<_>>(),
                [8, 12]
            );
            let pairs = clauses
                .iter()
                .find(|clause| clause.property == P::WiringPairs)
                .unwrap();
            assert_eq!(
                pairs.value,
                ConstraintValue::Alternatives(
                    [
                        "net/right/uplink",
                        "net/leaf/p[1]",
                        "net/left/uplink",
                        "net/leaf/p[0]"
                    ]
                    .map(str::to_owned)
                    .to_vec()
                )
            );
        } else {
            assert_eq!(evaluated.root.wiring_rules.len(), 2);
            let to = clauses
                .iter()
                .find(|clause| clause.property == P::WiringTo)
                .unwrap();
            assert_eq!(
                to.value,
                ConstraintValue::PinReferences {
                    pins: ["net/leaf/p[10]", "net/leaf/p[2]"]
                        .map(str::to_owned)
                        .to_vec()
                }
            );
        }
        let saved = term_graph::producer_fact(&current_stored, "hop_constraints").unwrap();
        let saved = saved.unwrap();
        assert_eq!(saved["wiring_rules"][0]["term"], term.0);
        assert_eq!(
            saved["wiring_rules"][0]["fact"]["rules"],
            json!(evaluated.root.wiring_rules)
        );
        assert_eq!(saved["wiring_rules"][0]["fact"]["clauses"], json!(clauses));
        assert_eq!(
            saved["wiring_rules"][0]["fact"]["pins"]
                .as_object()
                .unwrap()
                .len(),
            4
        );
        assert_eq!(
            saved["coverage"],
            if with_cell {
                "cell_scopes_and_wiring_rules"
            } else {
                "wiring_rules"
            }
        );
        assert!(old
            .graph
            .term_fact(i64::from(term.0), "wiring_hop_capture")
            .is_none());
        let old = term_graph::producer_fact(&old, "hop_constraints").unwrap();
        if with_cell {
            let old = old.unwrap();
            assert_eq!(old["coverage"], "cell_scopes");
            assert_eq!(old["cell_scopes"], saved["cell_scopes"]);
        } else {
            assert!(old.is_none());
        }
    }

    for (script, expected) in [
        (
            explicit.to_owned() + "set_property RT_WIRING_PATTERN one_to_one $rule\n",
            "conflicting RT_WIRING_PATTERN on explicit",
        ),
        (
            explicit.replace("[list $r $p1] [list $l $p0]", "[list $r $p0] [list $l $p1]"),
            "wiring_mismatch: from port net/left/nic0",
        ),
    ] {
        let source = switched(4);
        edit_script(&source, |old| old + &script);
        let err = compile(&source)
            .err()
            .expect("the physical archive check must reject invalid wiring");
        assert!(format!("{err:#}").contains(expected), "{err:#}");
    }
}

fn rejection(dir: &tempfile::TempDir, expected: &str, hard: bool) {
    let error = match compile(dir) {
        Ok(_) => panic!("expected rejection containing {expected:?}"),
        Err(err) => err,
    };
    let message = format!("{error:#}");
    assert!(message.contains(expected), "{message}");
    let infeasible = matches!(
        error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>(),
        Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(_))
    );
    assert_eq!(infeasible, hard, "{message}");
}
#[test]
fn switch_port_and_crossbar_traversals_count_exactly_and_caps_accumulate() {
    let valid = switched(4);
    edit_script(&valid, |s| {
        format!("{s}set_property RT_MAX_HOP_COUNT 5 [get_cells net]\n{s}")
    });
    let compiled = compile(&valid).expect("two cables plus two switch traversal edges = four");
    assert_eq!(
        compiled.fabric.required_reachability_domains["net"],
        vec!["net/left/nic0", "net/right/nic0"]
    );
    for order in ["3\n4", "4\n3"] {
        let invalid = switched(4);
        edit_script(&invalid, |s| {
            format!(
                "{}\n{}",
                s.lines().next().unwrap(),
                order
                    .lines()
                    .map(|n| format!("set_property RT_MAX_HOP_COUNT {n} [get_cells net]"))
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        });
        rejection(&invalid, "4 graph-edge hops, exceeding 3", true);
    }
}
#[test]
fn required_disconnected_domain_is_distinct_from_over_bound_and_has_origins() {
    let dir = panels();
    edit_script(&dir, |_| {
        "set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^rack/pairs\\[[0-2]\\]/unit/(left|right)/uplink$}] [get_cells rack]\nset_property RT_MAX_HOP_COUNT 100 [get_cells rack]\n".into()
    });
    rejection(&dir, "unreachable (not a finite hop distance)", true);
    let error = format!("{:#}", compile(&dir).err().unwrap());
    assert!(
        error.contains("constraints.tcl") && error.contains("hop domain rack"),
        "{error}"
    );
}
#[test]
fn explicit_domains_reject_missing_coverage_overlap_and_unknown_bindings() {
    let missing = panels();
    edit_script(&missing, |s| {
        s.lines()
            .filter(|l| !l.contains("pairs[2]"))
            .collect::<Vec<_>>()
            .join("\n")
    });
    rejection(&missing, "omit NIC terminals", false);
    let overlap = panels();
    edit_script(&overlap, |s| {
        format!("{s}set_property RT_REACHABILITY_TERMINALS [concat [get_pins {{rack/pairs[0]/unit/left/uplink}}] [get_pins {{rack/pairs[0]/unit/right/uplink}}]] [get_cells rack]\n")
    });
    rejection(&overlap, "overlapping reachability terminal", false);
    let unknown = panels();
    edit_script(&unknown, |s| {
        s.replace(
            "rack/pairs[0]/unit/left/uplink",
            "rack/pairs[0]/unit/left_port",
        )
    });
    rejection(
        &unknown,
        "no supported direct scalar/indexed terminal binding",
        false,
    );
    let wrong_kind = switched(4);
    edit_script(&wrong_kind, |s| {
        s.replace("get_pins net/left/uplink", "get_cells net/left")
    });
    rejection(&wrong_kind, "typed pin references", false);
    let cap_only = switched(4);
    edit_script(&cap_only, |s| {
        s.lines().skip(1).collect::<Vec<_>>().join("\n")
    });
    rejection(
        &cap_only,
        "requires explicit RT_REACHABILITY_TERMINALS",
        false,
    );
}
#[test]
fn persisted_domains_bounds_and_terminal_bindings_are_revalidated() {
    use fabric_engine::build::domains::HopBound;
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use fabric_engine::verilog_hops::flat_hop_failure;
    use fabric_model::optical::ConstraintMode;

    let dir = switched(4);
    let entry = dir.path().join("design.v");
    let compiled = compile(&dir).unwrap();
    compiled.assert_round_trip();
    let hash = fabric_trust::fabric_def_identity(&compiled.fabric).unwrap();
    let mut changed = compiled.fabric.clone();
    changed.required_reachability_domains.clear();
    assert_ne!(hash, fabric_trust::fabric_def_identity(&changed).unwrap());

    // Stale semantic ID on a deserialized ConstraintObligation rejects before graph validation.
    let hop = compiled.producer_fact("hop_constraints").unwrap();
    let cls0 = &hop["cell_scopes"][0]["fact"]["classes"][0];
    let clauses0 = cls0
        .get("scope")
        .and_then(|s| s.get("clauses"))
        .or_else(|| cls0.get("effective").and_then(|e| e.get("clauses")))
        .expect("cell_hop_capture class clauses");
    let mut raw_clause = clauses0[1].clone();
    assert_eq!(raw_clause["property"], "MaxHopCount");
    let mut clause: fabric_verilog::constraints::ConstraintObligation =
        serde_json::from_value(raw_clause.clone()).unwrap();
    clause.value = fabric_verilog::constraints::ConstraintValue::Unsigned(3);
    raw_clause["value"] = json!(3);
    assert!(
        serde_json::from_value::<fabric_verilog::constraints::ConstraintObligation>(raw_clause)
            .is_err(),
        "stale semantic IDs must reject before graph validation"
    );
    let (_, failure) = flat_hop_failure(
        &compiled.fabric,
        &[HopBound {
            scope: "net".into(),
            max: 3,
            origins: "constraints.tcl:2".into(),
            clauses: vec![clause],
        }],
    )
    .unwrap()
    .unwrap();
    assert!(failure.contains("exceeding 3"), "{failure}");

    // Deleting required_reachability_domains or tampering cell_hop_capture in model.sqlite
    // fails seal check and fails source-anchored rebuild_matching.
    for sql in [
        "DELETE FROM physical_fact WHERE collection = 'domain_decls'",
        "DELETE FROM definition_assessment WHERE name = 'cell_hop_capture'",
    ] {
        let copy = compiled.clone_archive();
        {
            let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            let changed = db.execute(sql, []).unwrap();
            assert!(changed > 0, "{sql}");
        }
        assert!(physical::open_archive(copy.path()).is_err());
        let forged_seal = phys::reseal(copy.path());
        let rebuild_dir = tempfile::tempdir().unwrap();
        assert!(physical::rebuild_matching(
            &entry,
            rebuild_dir.path(),
            ConstraintMode::Strict,
            &forged_seal
        )
        .is_err());
    }
}
#[test]
fn domain_without_cap_retains_reachability_and_zero_cap_is_invalid() {
    let dir = switched(4);
    edit_script(&dir, |s| s.lines().take(1).collect::<Vec<_>>().join("\n"));
    compile(&dir).unwrap();
    let dir = panels();
    edit_script(&dir, |s| {
        s.replace("RT_MAX_HOP_COUNT 1", "RT_MAX_HOP_COUNT 0")
    });
    rejection(&dir, "integer in 1", false);
}

#[test]
fn singleton_domains_are_explicit_and_do_not_claim_isolation() {
    let dir = switched(4);
    edit_script(&dir, |_| {
        "set_property RT_REACHABILITY_TERMINALS [get_pins net/left/uplink] [get_cells net/left]\nset_property RT_REACHABILITY_TERMINALS [get_pins net/right/uplink] [get_cells net/right]\nset_property RT_MAX_HOP_COUNT 1 [get_cells net/left]\n".into()
    });
    let compiled = compile(&dir).unwrap();
    assert_eq!(compiled.fabric.required_reachability_domains.len(), 2);
    assert_eq!(
        compiled.fabric.connections.len(),
        2,
        "a domain declaration is not physical isolation"
    );
}

#[test]
fn graph_writer_cannot_replace_authored_domains_with_global_scope() {
    use fabric_graph::{GraphBuilder, ReachabilityScopeContract, TopologyMetadata};
    let dir = panels();
    let compiled = compile(&dir).unwrap();
    let graph_dir = tempfile::tempdir().unwrap();
    let fabric = &compiled.fabric;
    let count = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        graph_dir.path(),
        TopologyMetadata {
            name: "scope-mutation".into(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    let error = fabric_engine::lower_fabric_to_graph(
        fabric,
        ReachabilityScopeContract::Global,
        &mut builder,
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("authored reachability domains"),
        "{error}"
    );
}

#[test]
fn independent_lower_validation_rejects_persisted_scope_substitution() {
    use fabric_graph::{EdgeSink, GraphBuilder, ReachabilityScopeContract, TopologyMetadata};
    let dir = panels();
    let compiled = compile(&dir).unwrap();
    let mut substitute = compiled.fabric.clone();
    substitute.required_reachability_domains.clear();
    let graph_dir = tempfile::tempdir().unwrap();
    let count = fabric_engine::graph_lowering_cardinality(&substitute).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        graph_dir.path(),
        TopologyMetadata {
            name: "scope-substitution".into(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(
        &substitute,
        ReachabilityScopeContract::Global,
        &mut builder,
    )
    .unwrap();
    builder.finish().unwrap();
    drop(builder);
    let graph = fabric_graph::FabricGraph::open(graph_dir.path()).unwrap();
    let unmet = fabric_trust::validate_lower(&compiled.fabric, &graph).unwrap();
    assert!(
        unmet
            .iter()
            .any(|u| u.to_string().contains("reachability domain")),
        "{unmet:?}"
    );
}

#[test]
fn independent_domain_comparison_is_order_insensitive_and_rejects_partition_mutations() {
    use fabric_graph::{
        EdgeSink, GraphBuilder, ReachabilityDomain, ReachabilityScopeContract, TopologyMetadata,
    };
    let dir = panels();
    let compiled = compile(&dir).unwrap();
    let ReachabilityScopeContract::Domains(original) =
        fabric_engine::native_reachability_scope_contract(&compiled.fabric).unwrap()
    else {
        panic!("expected domains")
    };
    let mut reordered = original.clone();
    reordered.reverse();
    for domain in &mut reordered {
        domain.compute_vertices.reverse();
    }
    let mut merged = original.clone();
    let removed = merged.remove(1);
    merged[0].compute_vertices.extend(removed.compute_vertices);
    let mut split = original.clone();
    let removed = split[0].compute_vertices.pop().unwrap();
    split.push(ReachabilityDomain::new(vec![removed]));
    let mut exchanged = original.clone();
    let a = exchanged[0].compute_vertices[0];
    exchanged[0].compute_vertices[0] = exchanged[1].compute_vertices[0];
    exchanged[1].compute_vertices[0] = a;
    for (domains, valid) in [
        (reordered, true),
        (merged, false),
        (split, false),
        (exchanged, false),
    ] {
        let scope = ReachabilityScopeContract::Domains(domains);
        let fabric = &compiled.fabric;
        if !valid {
            // The mutated partition must be rejected against the authored
            // fabric; this sink is discarded after the rejection.
            let rejected_dir = tempfile::tempdir().unwrap();
            let rejected_count = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
            let mut rejected = GraphBuilder::new_with_exact_lowering_capacity(
                rejected_dir.path(),
                TopologyMetadata {
                    name: "domain-permutation-rejected".into(),
                    num_vertices: rejected_count.num_vertices,
                    estimated_edges: rejected_count.num_edges,
                },
                rejected_count.num_cables,
            )
            .unwrap();
            assert!(
                fabric_engine::lower_fabric_to_graph(fabric, scope.clone(), &mut rejected).is_err()
            );
        }
        let mut substitute = compiled.fabric.clone();
        substitute.required_reachability_domains.clear();
        let lowered = if valid { fabric } else { &substitute };
        let graph_dir = tempfile::tempdir().unwrap();
        let count = fabric_engine::graph_lowering_cardinality(lowered).unwrap();
        let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
            graph_dir.path(),
            TopologyMetadata {
                name: "domain-permutation".into(),
                num_vertices: count.num_vertices,
                estimated_edges: count.num_edges,
            },
            count.num_cables,
        )
        .unwrap();
        fabric_engine::lower_fabric_to_graph(lowered, scope, &mut builder).unwrap();
        builder.finish().unwrap();
        drop(builder);
        let graph = fabric_graph::FabricGraph::open(graph_dir.path()).unwrap();
        let unmet = fabric_trust::validate_lower(&compiled.fabric, &graph).unwrap();
        assert_eq!(unmet.is_empty(), valid, "{unmet:?}");
    }
}

#[test]
fn cabled_switch_ports_are_admitted_in_root_and_block_domains() {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let path = switched(3);
    std::fs::write(
        path.path().join("design.v"),
        r#"
module island;
 wire [15:0] a,b;
 rt_leaf16 left(.p(a));
 rt_leaf16 right(.p(b));
 rt_fiber #(.LENGTH_MM(1000)) first(.a(a[0]),.b(b[0]));
 rt_fiber #(.LENGTH_MM(1000)) second(.a(a[1]),.b(b[1]));
endmodule
module design; island net(); endmodule
"#,
    )
    .unwrap();
    let input = path.path().join("design.v");
    let constraints = path.path().join("constraints.tcl");
    let build_error = || {
        let out = tempfile::tempdir().unwrap();
        format!(
            "{:#}",
            physical::build_archive(&input, out.path(), ConstraintMode::Strict, false)
                .err()
                .unwrap()
        )
    };
    let cases = [
        ("net/", "", "", 3),
        ("", "current_block island {\n", "}\n", 4),
    ];
    for (prefix, open, close, bound_line) in cases {
        let script = format!(
            "{open}create_network_domain members\n\
             set_property RT_REACHABILITY_TERMINALS [list {{*}}[get_pins {{{prefix}left/p[0]}}] {{*}}[get_pins {{{prefix}right/p[1]}}]] [get_domains members]\n\
             set_property RT_MAX_HOP_COUNT 3 [get_domains members]\n{close}"
        );
        std::fs::write(&constraints, &script).unwrap();
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let (_tmp, _built, stored) = phys::build_stored(&input, false).unwrap();
        let model = &stored.model;
        let expected_key = if prefix == "net/" {
            "domain:members"
        } else {
            "domain:net%3Amembers"
        };
        let (_, got) = fabric_engine::build::domains::inspect_domain(model, model, expected_key, 2)
            .unwrap()
            .unwrap();
        assert_eq!(got, ["net/left/p0", "net/right/p1"]);
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );

        let flat = stored.fabric().unwrap();
        let (key, expected) = flat.required_reachability_domains.iter().next().unwrap();
        assert_eq!(key, expected_key);
        assert_eq!(expected, &["net/left/p0", "net/right/p1"]);
        let scope = fabric_engine::native_reachability_scope_contract(&flat).unwrap();
        let (graph, _) =
            fabric_verify::generators::build_graph_from_def_with_scope(&flat, scope).unwrap();
        let graph_scope = graph.reachability_scope().unwrap();
        assert_eq!(graph_scope.domain_count(), 1);
        let names: Vec<_> = graph_scope
            .domain(0)
            .unwrap()
            .iter()
            .map(|&vertex| graph.vertex(vertex).unwrap().path().to_owned())
            .collect();
        assert_eq!(&names, expected);
        if prefix == "net/" {
            let mut inferred = flat.clone();
            inferred.required_reachability_domains.clear();
            let scope = fabric_engine::native_reachability_scope_contract(&inferred).unwrap();
            let (graph, _) =
                fabric_verify::generators::build_graph_from_def_with_scope(&inferred, scope)
                    .unwrap();
            assert!(graph
                .reachability_scope()
                .unwrap()
                .domain(0)
                .unwrap()
                .is_empty());
        }

        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        std::fs::write(
            &constraints,
            script.replace("RT_MAX_HOP_COUNT 3", "RT_MAX_HOP_COUNT 2"),
        )
        .unwrap();
        let error = build_error();
        assert!(error.contains("3 graph-edge hops, exceeding 2"), "{error}");
        assert!(
            error.contains("net/left/p0") && error.contains("net/right/p1"),
            "{error}"
        );
        assert!(error.contains(&format!("hop domain {key}:")), "{error}");
        assert!(
            error.contains(&format!("constraints.tcl:{bound_line} RT_MAX_HOP_COUNT")),
            "{error}"
        );

        std::fs::write(&constraints, script.replace("right/p[1]", "right/p[2]")).unwrap();
        let error = build_error();
        assert!(
            error.contains("pin net/right/p[2] does not identify a lowered terminal"),
            "{error}"
        );

        let duplicate = script.replace(
            "[list ",
            &format!("[list {{*}}[get_pins -regexp {{^{prefix}left/p\\[0\\]$}}] "),
        );
        std::fs::write(&constraints, duplicate).unwrap();
        let error = build_error();
        assert!(
            error.contains("duplicate member") && error.contains("left/p[0]"),
            "{error}"
        );
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
}

fn parent_cabled_switch_ports() -> tempfile::TempDir {
    let dir = switched(2);
    let input = dir.path().join("design.v");
    std::fs::write(
        &input,
        r#"
module island(inout wire [1:0] uplinks);
  wire [13:0] unused;
  rt_leaf16 left(.p({unused,uplinks}));
endmodule
module design;
  wire [1:0] a;
  wire [15:0] b;
  island net(.uplinks(a));
  rt_leaf16 right(.p(b));
  rt_fiber #(.LENGTH_MM(1000)) first(.a(a[0]),.b(b[0]));
  rt_fiber #(.LENGTH_MM(1000)) second(.a(a[1]),.b(b[1]));
endmodule
"#,
    )
    .unwrap();
    std::fs::write(dir.path().join("constraints.tcl"), r#"current_block island {
create_network_domain members
set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins {left/p[0]}] {*}[get_pins {left/p[1]}]] [get_domains members]
set_property RT_MAX_HOP_COUNT 2 [get_domains members]
}
"#).unwrap();
    dir
}

#[test]
fn a_block_domain_can_name_switch_ports_cabled_by_its_parent() {
    let dir = parent_cabled_switch_ports();
    let input = dir.path().join("design.v");
    let built = compile(&dir).unwrap();
    let flat = &built.fabric;
    let (key, expected) = flat.required_reachability_domains.iter().next().unwrap();
    assert_eq!(expected, &["net/left/p0", "net/left/p1"]);
    let model = &built.stored.model;
    let (_, members) = fabric_engine::build::domains::inspect_domain(model, model, key, 2)
        .unwrap()
        .unwrap();
    assert_eq!(&members, expected);

    let graph = fabric_engine::term_graph::local_graph::LocalGraphs::from_physical_model(
        model,
        &built.stored.graph,
    )
    .unwrap();
    let chains = chain_law::check(&graph, flat, &flat.required_reachability_domains).unwrap();
    assert_eq!((chains.own_hub_port, chains.pairs), (2, 4));

    let constraints = dir.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&constraints).unwrap();
    std::fs::write(
        &constraints,
        script.replace("RT_MAX_HOP_COUNT 2", "RT_MAX_HOP_COUNT 1"),
    )
    .unwrap();
    let term_error = format!("{:#}", compile(&dir).err().unwrap());
    let witness = format!(
        "hop domain {key}: path net/left/p0 -> net/left/p1 is 2 graph-edge hops, exceeding 1"
    );
    assert!(term_error.contains(&witness), "{term_error}");

    std::fs::write(&constraints, script).unwrap();
    let hdl = std::fs::read_to_string(&input).unwrap();
    std::fs::write(
        &input,
        hdl.replace(
            "  island net(.uplinks(a));",
            "  island net(.uplinks(a));\n  island open_net();",
        ),
    )
    .unwrap();
    let term_error = format!("{:#}", compile(&dir).err().unwrap());
    assert!(
        term_error.contains("cabled in only some placements of its block"),
        "{term_error}"
    );
}

#[test]
fn open_member_scopes_use_each_path_inside_the_repeated_closed_parent() {
    use fabric_engine::{
        build::{
            domains::paired_bridges::direct_pair_cuts, domains::HopBound, hop_bound::HopProof,
            scoped, term_lower_with_report, BuildCx,
        },
        model_store,
        term_graph::{
            connectivity::{Engine, KIND_ENDPOINT},
            folds,
            local_graph::{rows_with_logical_incidence, LocalGraphs},
            physical_cuts::summarize_bridge_facts,
        },
        verilog,
        verilog_hops::flat_hop_failure,
    };
    use fabric_model::{domain_words::Vocabulary, optical::ConstraintMode};
    use fabric_verify::{
        design_validation::{with_design_validation, DesignCheckInputs},
        generators::build_graph_from_def_with_scope,
    };
    use fabric_verilog::{elaborate::Elaborator, project::Project};

    let dir = switched(4);
    let input = dir.path().join("design.v");
    std::fs::write(
        &input,
        r#"
module section(inout wire [1:0] up);
  wire [14:0] unused_left, unused_right;
  rt_leaf16 left(.p({unused_left,up[0]}));
  rt_leaf16 right(.p({unused_right,up[1]}));
endmodule
module bay;
  wire [1:0] short, long;
  wire [15:0] p;
  section a_short(.up(short));
  section b_long(.up(long));
  rt_leaf16 transit(.p(p));
  rt_fiber #(.LENGTH_MM(1000)) direct(.a(short[0]),.b(short[1]));
  rt_fiber #(.LENGTH_MM(1000)) first(.a(long[0]),.b(p[0]));
  rt_fiber #(.LENGTH_MM(1000)) second(.a(p[1]),.b(long[1]));
endmodule
module design;
  bay a();
  bay z();
endmodule
"#,
    )
    .unwrap();
    let constraints = dir.path().join("constraints.tcl");
    let script = r#"current_block section {
create_network_domain members
set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins {left/p[0]}] {*}[get_pins {right/p[0]}]] [get_domains members]
set_property RT_MAX_HOP_COUNT 4 [get_domains members]
}
"#;
    std::fs::write(&constraints, script).unwrap();
    let flat = compile(&dir).expect("the two short and two long paths satisfy cap four");
    let expected = ["a/a_short", "a/b_long", "z/a_short", "z/b_long"].map(|scope| {
        (
            format!("domain:{}%3Amembers", scope.replace('/', "%2F")),
            vec![format!("{scope}/left/p0"), format!("{scope}/right/p0")],
        )
    });
    assert_eq!(
        flat.fabric.required_reachability_domains,
        expected.clone().into_iter().collect()
    );

    // The real grouped producer must distinguish the owning forwarding
    // attachment from the near and far end of a hubless direct link.
    {
        use fabric_engine::build::skeleton::SkeletonAll;
        let project = Project::load(&input).unwrap();
        let (registry, _) = verilog::read_specifications(&project).unwrap();
        let mut elaborator = Elaborator::default();
        elaborator.omit_index_copies = true;
        let blocks = elaborator
            .elaborate_blocks(&project, &Default::default())
            .unwrap();
        let scoped = scoped::evaluate(&project, &blocks).unwrap();
        let cx = BuildCx::new(&blocks, &registry)
            .unwrap()
            .with_scoped(&scoped);
        let skeleton = cx
            .get::<SkeletonAll>(fabric_engine::build::constraints::Whole)
            .unwrap();
        let model = fabric_engine::build::term_lower(&cx).unwrap();
        let graph = folds::physical_graph(&cx, &model).unwrap();
        let distances = fabric_engine::term_graph::physical_hops::Distances::new(&graph);
        for (key, members) in &expected {
            let component = skeleton.components.iter().find(|c| &c.key == key).unwrap();
            for (ordinal, member) in members.iter().enumerate() {
                let owner = member.rsplit_once('/').unwrap().0;
                assert!(
                    component.port_groups.iter().any(|group| {
                        group.forwarding
                            && group.port.name == *member
                            && group.anchor.name == format!("{owner}#crossbar")
                            && group.ordinal == ordinal as u64
                    }),
                    "{key}: member {ordinal} {member} lacks its forwarding group: {:?}",
                    component.port_groups
                );
            }
            if key.contains("short") {
                assert_eq!(component.split_chains.len(), 1, "{key}");
                assert_eq!(
                    component.split_chains[0].members,
                    [Some(0), Some(1)],
                    "{key}"
                );
            } else {
                assert_eq!(component.split_chains.len(), 2, "{key}");
                let bay = members[0].split('/').next().unwrap();
                let mut peers = Vec::new();
                for chain in &component.split_chains {
                    let far = chain.far_attachment.as_ref().unwrap();
                    let (first, second) = distances.edge_ends(&far.owner, far.edge).unwrap();
                    let index = usize::from(chain.members[0].is_some());
                    let port = &chain.ports[index];
                    let anchor = if first == port.terminal {
                        second
                    } else {
                        assert_eq!(second, port.terminal);
                        first
                    };
                    assert_eq!(
                        distances.name(&anchor).unwrap(),
                        format!("{bay}/transit#crossbar")
                    );
                    peers.push(port.name.clone());
                }
                peers.sort();
                assert_eq!(
                    peers,
                    [format!("{bay}/transit/p0"), format!("{bay}/transit/p1")]
                );
            }
        }
    }

    for ((key, members), diameter) in expected.iter().zip([1, 4, 1, 4]) {
        let bound = HopBound {
            scope: key.clone(),
            max: 0,
            origins: "oracle".into(),
            clauses: Vec::new(),
        };
        let (_, failure) = flat_hop_failure(&flat.fabric, &[bound]).unwrap().unwrap();
        assert_eq!(
            failure,
            format!(
                "oracle: hop domain {key}: path {} -> {} is {diameter} graph-edge hops, exceeding 0",
                members[0], members[1]
            )
        );
    }

    let strict = script.replace("RT_MAX_HOP_COUNT 4", "RT_MAX_HOP_COUNT 1");
    let long_key = &expected[1].0;
    let witness = format!(
        "hop domain {long_key}: path a/b_long/left/p0 -> a/b_long/right/p0 is 4 graph-edge hops, exceeding 1"
    );

    let flat_scope = fabric_engine::native_reachability_scope_contract(&flat.fabric).unwrap();
    let (flat_graph, _flat_dir) =
        build_graph_from_def_with_scope(&flat.fabric, flat_scope).unwrap();
    let (expected_bridge, _) = with_design_validation(
        DesignCheckInputs {
            fabric: &flat.fabric,
            producer: &Default::default(),
        },
        flat_graph,
        Default::default(),
        |mut report| {
            Ok(report
                .page(None, (report.summary().total as usize).max(1))?
                .items
                .into_iter()
                .find(|row| row.check.check_name() == "graph.no_bridges")
                .unwrap()
                .check)
        },
    )
    .unwrap();
    let expected_bridge = serde_json::to_value(&expected_bridge).unwrap();
    assert_eq!(
        expected_bridge["details"]["sample_fabric_bridges"],
        json!(["a/direct", "a/first", "a/second", "z/direct", "z/first", "z/second"])
    );
    assert_eq!(
        expected_bridge["details"]["sample_fabric_bridge_lost_required_pairs"],
        json!([1, 1, 1, 1, 1, 1])
    );
    assert_eq!(expected_bridge["passed"], false);

    // Pre-build crossed_flat before taking the zero-flat-expansion counter snapshot.
    let original_hdl = std::fs::read_to_string(&input).unwrap();
    let crossed_hdl = original_hdl
        .replace(".b(short[1])", ".b(long[1])")
        .replace(".a(p[1]),.b(long[1])", ".a(p[1]),.b(short[1])");
    std::fs::write(&input, &crossed_hdl).unwrap();
    std::fs::write(&constraints, "").unwrap();
    let crossed_flat = compile(&dir).unwrap().fabric;
    std::fs::write(&input, &original_hdl).unwrap();
    std::fs::write(&constraints, script).unwrap();

    let before = model_store::flat_expansions_on_this_thread();
    std::fs::write(&constraints, &strict).unwrap();
    let fail_out = tempfile::tempdir().unwrap();
    let normal_error = format!(
        "{:#}",
        model_store::physical::build_archive(
            &input,
            fail_out.path(),
            ConstraintMode::Strict,
            false
        )
        .err()
        .unwrap()
    );
    assert!(normal_error.contains(&witness), "{normal_error}");
    std::fs::write(&constraints, script).unwrap();

    let weighted = script.trim_end().strip_suffix('}').unwrap();
    std::fs::write(
        &constraints,
        format!("{weighted}set_property RT_MAX_LATENCY_PS 100000000 [get_domains members]\n}}\n"),
    )
    .unwrap();
    let archives = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&input, archives.path(), ConstraintMode::Strict, false)
        .expect("all four weighted domains are proved in their repeated closed parent");
    let (_, db) = model_store::physical::open_archive(archives.path()).unwrap();
    let saved = model_store::physical::load_primary(&db)
        .unwrap()
        .latency_bounds()
        .unwrap()
        .unwrap();
    assert_eq!(saved.domains.len(), 2);
    for representative in saved.domains {
        assert_eq!(representative.instances, 2);
    }
    // Use stated fixture figures so the direct and transit routes yield different
    // latency bounds. The long route leaves the declaring section but stays in its bay.
    let specs = dir.path().join("devices.json");
    let original_specs = std::fs::read(&specs).unwrap();
    state_switch_path_figures(dir.path());
    let limit = std::fs::read_to_string(&constraints)
        .unwrap()
        .replace("100000000", "16999");
    std::fs::write(&constraints, limit).unwrap();
    let strict_fail = tempfile::tempdir().unwrap();
    let term_error = model_store::physical::build_archive(
        &input,
        strict_fail.path(),
        ConstraintMode::Strict,
        false,
    )
    .err()
    .unwrap();
    assert!(
        format!("{term_error:#}").contains("a/b_long"),
        "{term_error:#}"
    );
    let warn_archive = tempfile::tempdir().unwrap();
    let warn_built = model_store::physical::build_archive(
        &input,
        warn_archive.path(),
        ConstraintMode::Warn,
        false,
    )
    .unwrap();
    let (_, warn_db) = model_store::physical::open_archive(warn_archive.path()).unwrap();
    let warn_saved = model_store::physical::load_primary(&warn_db)
        .unwrap()
        .latency_bounds()
        .unwrap()
        .unwrap();
    assert_eq!(warn_built.checks.latency.as_ref(), Some(&warn_saved));
    assert_eq!(warn_saved.domains.len(), 2);
    let delays: Vec<_> = warn_saved
        .domains
        .iter()
        .map(|row| (row.worst_ps, row.instances))
        .collect();
    assert_eq!(delays, [(5000, 2), (17000, 2)]);
    std::fs::write(specs, original_specs).unwrap();
    std::fs::write(&constraints, script).unwrap();

    let archive = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&input, archive.path(), ConstraintMode::Strict, false)
            .expect("both repeated open scopes proved");
    let bridge_row = sealed
        .checks
        .report
        .checks()
        .iter()
        .find(|row| row.check_name() == "graph.no_bridges")
        .unwrap();
    assert_eq!(serde_json::to_value(bridge_row).unwrap(), expected_bridge);
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &input,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(sealed.seal, replay_seal);

    let (_, normal_db) = model_store::physical::open_archive(archive.path()).unwrap();
    let normal_stored = model_store::physical::load_primary(&normal_db).unwrap();
    let model = &normal_stored.model;
    let bays = &model.cells[&model.root];
    assert_eq!(bays.len(), 2);
    assert_eq!(bays[0].child, bays[1].child);
    let sections: Vec<_> = model.cells[&bays[0].child]
        .iter()
        .filter(|cell| cell.original_module == "section")
        .collect();
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0].child, sections[1].child);
    let declaration = sections[0].child;

    // Swap the two right attachments. Both components still have two members
    // of the same class, but they no longer contain one whole authored pair.
    std::fs::write(&input, &crossed_hdl).unwrap();
    let crossed_fail_out = tempfile::tempdir().unwrap();
    let independent = format!(
        "{:#}",
        model_store::physical::build_archive(
            &input,
            crossed_fail_out.path(),
            ConstraintMode::Strict,
            false
        )
        .err()
        .unwrap()
    );
    assert!(
        independent
            .contains("required terminals a/a_short/left/p0 -> a/a_short/right/p0 are unreachable"),
        "{independent}"
    );
    let project = Project::load(&input).unwrap();
    let (registry, _) = verilog::read_specifications(&project).unwrap();
    let mut elaborator = Elaborator::default();
    elaborator.omit_index_copies = true;
    let blocks = elaborator
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    let scoped = scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);
    let crossed_skeleton = cx
        .get::<fabric_engine::build::skeleton::SkeletonAll>(
            fabric_engine::build::constraints::Whole,
        )
        .unwrap();
    for (key, _) in &expected {
        let component = crossed_skeleton
            .components
            .iter()
            .find(|item| &item.key == key)
            .unwrap();
        assert_eq!(component.port_groups.len(), 2, "{key}");
        assert!(!component.split_chains.is_empty(), "{key}");
        assert!(
            component
                .split_chains
                .iter()
                .all(|chain| { chain.members.iter().flatten().count() == 1 }),
            "{key}: a cable must not rejoin the two authored members after crossing"
        );
    }
    let (crossed_model, _, _) = term_lower_with_report(&cx).unwrap();
    let crossed_graph = folds::physical_graph(&cx, &crossed_model).unwrap();
    let histogram = |graph: &LocalGraphs| {
        Engine::default()
            .summarize(&graph.terms, graph.root, &[])
            .closed_components
            .into_iter()
            .filter(|((kind, _, _), _)| *kind == KIND_ENDPOINT)
            .collect::<Vec<_>>()
    };
    assert!(direct_pair_cuts(&crossed_model, &crossed_graph, 10)
        .unwrap()
        .is_none());

    let domains = &flat.fabric.required_reachability_domains;
    assert!(chain_law::check(&crossed_graph, &flat.fabric, domains)
        .unwrap_err()
        .contains("unexpected physical chain"));
    let crossed = chain_law::check(&crossed_graph, &crossed_flat, domains).unwrap();
    assert_eq!(crossed.domains, 4);
    assert_eq!(crossed.pairs, 16);
    assert_eq!(crossed.unreachable, 8);

    dir.close().unwrap();
    assert!(!input.exists());
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_for_graph(&db).unwrap();
    assert!(saved
        .graph
        .term_fact(i64::from(saved.model.root.0), "hop_bounds")
        .is_none());
    let rows: Vec<fabric_engine::build::hop_bound::HopFact> = serde_json::from_str(
        saved
            .graph
            .term_fact(i64::from(declaration.0), "hop_bounds")
            .unwrap(),
    )
    .unwrap();
    let graph = LocalGraphs::from_owned_rows(
        rows_with_logical_incidence(&saved.model, &saved.graph).unwrap(),
        i64::from(saved.model.root.0),
    )
    .unwrap();
    assert_eq!(histogram(&graph), histogram(&crossed_graph));
    let chains = chain_law::check(&graph, &flat.fabric, domains).unwrap();
    assert_eq!(chains.domains, 4);
    assert_eq!(chains.pairs, 16);
    assert_eq!(chains.unreachable, 0);
    assert!(chains.hub_member > 0, "{chains:?}");
    assert!(chains.member_member > 0, "{chains:?}");
    let cuts = direct_pair_cuts(&saved.model, &graph, 10).unwrap().unwrap();
    let kinds = fabric_engine::build::domains::stored_domain_member_kinds(&saved).unwrap();
    let summary = summarize_bridge_facts(&cuts, |class| {
        kinds
            .get(&(class as usize))
            .and_then(Option::as_ref)
            .map(Vocabulary::of)
    })
    .unwrap()
    .unwrap();
    assert_eq!(
        serde_json::to_value(fabric_validate::graph::word_no_bridges(&summary)).unwrap(),
        expected_bridge
    );
    assert_eq!(rows.len(), 2);
    for (i, row) in rows.iter().enumerate() {
        let (key, members) = &expected[i];
        assert_eq!(row.scope, *key);
        assert_eq!(
            (row.order, row.max, row.instances, row.terminals),
            (i, 4, 2, 2)
        );
        assert_eq!(
            (row.context.representative, row.context.stride),
            (i as u128, 2)
        );
        let lens: Vec<_> = row
            .context
            .runs
            .iter()
            .map(|[_, start, end]| end - start)
            .collect();
        assert_eq!(lens, [2, 2]);
        let endpoints = [members[0].clone(), members[1].clone()];
        let expected_proof = if i == 0 {
            HopProof::CertifiedBound {
                observed_lower_bound: 1,
                certified_upper_bound: 2,
                endpoints,
            }
        } else {
            HopProof::Measured {
                diameter: 4,
                endpoints,
            }
        };
        assert_eq!(row.proof, expected_proof);
    }
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn equal_length_hub_chains_keep_both_shortest_paths() {
    use fabric_engine::term_graph::{
        local_graph::LocalGraphs,
        physical_hops::{Distances, Terminal},
    };

    let dir = switched(7);
    let input = dir.path().join("design.v");
    std::fs::write(
        &input,
        r#"
module network;
  wire [15:0] p,q;
  wire a,b;
  rt_leaf16 first(.p(p)), second(.p(q));
  rt_server left(.uplink(a)), right(.uplink(b));
  rt_fiber #(.LENGTH_MM(1000)) ca(.a(a),.b(p[0]));
  rt_fiber #(.LENGTH_MM(1000)) cb(.a(b),.b(q[0]));
  rt_fiber #(.LENGTH_MM(1000)) through_one(.a(p[1]),.b(q[1]));
  rt_fiber #(.LENGTH_MM(1000)) through_two(.a(p[2]),.b(q[2]));
endmodule
module design; network net(); endmodule
"#,
    )
    .unwrap();

    let source = compile(&dir).unwrap();
    let flat = &source.fabric;
    let stored = &source.stored;
    let graph = LocalGraphs::from_physical_model(&stored.model, &stored.graph).unwrap();
    let compared = chain_law::check(&graph, flat, &flat.required_reachability_domains).unwrap();
    assert_eq!(
        (compared.pairs, compared.unreachable, compared.tied),
        (4, 0, 2)
    );

    let terminal = |name| {
        let (path, _, vertex) = graph.resolve_terminal(name).unwrap();
        Terminal { path, vertex }
    };
    let a = terminal("net/left/nic0");
    let b = terminal("net/right/nic0");
    let mut distances = Distances::new(&graph);
    let paths = distances.shortest_paths(&a, &b, 3);
    assert!(paths.complete);
    let names: Vec<Vec<String>> = paths
        .paths
        .iter()
        .map(|path| {
            path.iter()
                .map(|hop| distances.name(&hop.terminal).unwrap())
                .collect()
        })
        .collect();
    let paths: Vec<Vec<String>> = [1, 2]
        .into_iter()
        .map(|port| {
            vec![
                "net/first/p0".into(),
                "net/first#crossbar".into(),
                format!("net/first/p{port}"),
                format!("net/second/p{port}"),
                "net/second#crossbar".into(),
                "net/second/p0".into(),
                "net/right/nic0".into(),
            ]
        })
        .collect();
    assert_eq!(names, paths);
}

fn state_switch_path_figures(dir: &std::path::Path) {
    let specifications = dir.join("devices.json");
    let mut specs: Value =
        serde_json::from_slice(&std::fs::read(&specifications).unwrap()).unwrap();
    for part in specs["components"].as_array_mut().unwrap() {
        match part["id"].as_str().unwrap() {
            // These are authored figures for this test fixture.
            "illustrative.leaf16.v1" => {
                for mode in part["modes"].as_array_mut().unwrap() {
                    mode["forwarding_latency"] =
                        json!({"value": {"literal": 7000}, "unit": "picoseconds"});
                }
            }
            "illustrative.fiber.v1" => {
                part["cable"]["propagation_delay"] =
                    json!({"value": {"literal": 5000}, "unit": "picoseconds_per_meter"});
            }
            _ => {}
        }
    }
    std::fs::write(specifications, specs.to_string()).unwrap();
}

#[test]
fn physical_switch_members_keep_unknown_and_stated_latency_after_detachment() {
    use fabric_engine::model_store;
    use fabric_model::{latency::LatencyState, optical::ConstraintMode};

    let dir = parent_cabled_switch_ports();
    let input = dir.path().join("design.v");
    let file = dir.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&file).unwrap();
    let scope = script.trim_end().strip_suffix('}').unwrap();
    let set_latency = |cap| {
        std::fs::write(
            &file,
            format!("{scope}set_property RT_MAX_LATENCY_PS {cap} [get_domains members]\n}}\n"),
        )
        .unwrap();
    };
    let archives = tempfile::tempdir().unwrap();
    let mut cases = Vec::new();
    let mut save = |mode, expected_ps, state| {
        let archive_dir = archives.path().join(format!("{}", cases.len()));
        let built_archive =
            model_store::physical::build_archive(&input, &archive_dir, mode, false).unwrap();
        let latency = built_archive
            .checks
            .latency
            .clone()
            .expect("latency report present");
        let [domain] = latency.domains.as_slice() else {
            panic!("one authored latency verdict, got {latency:?}");
        };
        assert_eq!((domain.state, domain.worst_ps), (state, expected_ps));
        assert_eq!(domain.exact, state != LatencyState::Unknown);
        assert_eq!(
            domain.furthest,
            ("net/left/p0".into(), "net/left/p1".into())
        );
        let (_, db) = model_store::physical::open_archive(&archive_dir).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let model = &saved.model;
        let declaring = model.cells[&model.root]
            .iter()
            .find(|cell| cell.original_module == "island")
            .unwrap()
            .child;
        let replay_dir = archives.path().join(format!("{}-replay", cases.len()));
        let replay_seal =
            model_store::physical::rebuild_matching(&input, &replay_dir, mode, &built_archive.seal)
                .unwrap();
        assert_eq!(built_archive.seal, replay_seal);
        cases.push((archive_dir, declaring, latency));
    };
    set_latency(100_000_000);
    for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
        save(mode, 0, LatencyState::Unknown);
    }

    state_switch_path_figures(dir.path());

    set_latency(7_000);
    save(ConstraintMode::Strict, 7_000, LatencyState::WithinBound);
    set_latency(6_999);
    let fail_dir = tempfile::tempdir().unwrap();
    let normalized = model_store::physical::build_archive(
        &input,
        fail_dir.path(),
        ConstraintMode::Strict,
        false,
    )
    .err()
    .unwrap();
    assert!(
        format!("{normalized:#}").contains("net/left/p0 -> net/left/p1 takes 7000 ps"),
        "{normalized:#}"
    );
    save(ConstraintMode::Warn, 7_000, LatencyState::OverBound);

    dir.close().unwrap();
    assert!(!input.exists());
    for (archive_dir, declaring, report) in cases {
        let (_, db) = model_store::physical::open_archive(&archive_dir).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.latency_bounds().unwrap().unwrap(), report);
        let declaring_bounds: fabric_model::latency::LatencyBounds = serde_json::from_str(
            saved
                .graph
                .term_fact(i64::from(declaring.0), "latency_bounds")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(declaring_bounds, report);
        assert!(saved
            .graph
            .term_fact(i64::from(saved.model.root.0), "latency_bounds")
            .is_none());
    }
}
