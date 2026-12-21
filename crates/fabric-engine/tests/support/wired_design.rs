// Shared by the wired-design verification tests (RT-ARCH-809): the expected cables, endpoint
// chains and inventory of a design written as formulas of its parameters, the violation check
// of a built model against them (cable multiset, panel chains and faces, segment lengths,
// reachability domains, panels, racks, transceivers) and the graph-distance check. Include with
// `include!("support/wired_design.rs");` after `topology_analysis.rs` and `use topo::*;`; the
// includer imports `FabricDef`, `BTreeMap`, `BTreeSet` and `HashMap`.
/// One expected cable: `key` is an exact port; `end` is the other exact port or only its device
/// (when the library's port mapper chooses which of the device's ports to use).
enum End {
    Port(String),
    Device(String),
}

struct Cable {
    key: String,
    end: End,
    mm: u64,
}

/// The expected design: direct cables, endpoint attachments (computer NIC to a switch port through
/// a patch, trunk and drop segment) and the facts counted per device class.
struct Expected {
    direct: Vec<Cable>,
    /// (NIC port, switch port, [patch, trunk, drop] mm, compute panel and face, switch panel face)
    endpoints: Vec<Endpoint>,
    computes: usize,
    switches: usize,
    racks: usize,
    panels: usize,
    /// Ports per switch, by tier name; a switch of any other tier is a violation.
    radix: Vec<(&'static str, usize)>,
    /// Whether every device port carries one transceiver (false when some device class, such as
    /// an NVLink tray, has ports that carry none).
    transceivers: bool,
    /// The reachability domains: each the set of NIC ports it must hold.
    domains: Vec<BTreeSet<String>>,
    /// Graph hops are measured between NIC ports of these sampled computers.
    sample: Vec<String>,
}

struct Endpoint {
    nic: String,
    /// The switch end: the exact port, or the switch alone when the panel order is not fixed.
    to: End,
    segments: [u64; 3],
    compute_face: Option<(String, usize)>,
    switch_face: Option<(String, usize)>,
}

mod rotating {
    include!("rotating_tier_formula.rs");
}

/// The port index source `s` link `k` receives at destination `(s + k) % dests` in the
/// round-robin ("rotating tier") allocation the striping libraries implement, from the exact
/// rotating-tier formula (`rotating_tier_formula.rs`, the arithmetic of `rt_rotating_tier_ports`).
fn arrival_ports(sources: usize, links: usize, dests: usize) -> Vec<Vec<usize>> {
    (0..sources)
        .map(|s| {
            (0..links)
                .map(|k| {
                    let (d, port) = rotating::rotating_destination(s, k, dests, links);
                    assert_eq!(d, (s + k) % dests);
                    port
                })
                .collect()
        })
        .collect()
}

fn device(port: &str) -> &str {
    split(port).0
}

/// Every violation of the expected wiring and inventory. Empty means the fabric is right.
fn structure_violations(
    f: &FabricDef,
    view: &fabric_model::materialized::MaterializedView,
    e: &Expected,
) -> Vec<String> {
    let mut bad = Vec::new();
    macro_rules! note {
        ($ok:expr, $what:expr $(,)?) => {
            if !$ok {
                bad.push($what);
            }
        };
    }
    note!(
        f.computes.len() == e.computes,
        format!("computers {} != {}", f.computes.len(), e.computes),
    );
    note!(
        f.switches.len() == e.switches,
        format!("switches {} != {}", f.switches.len(), e.switches),
    );
    note!(
        f.racks.len() == e.racks,
        format!("racks {} != {}", f.racks.len(), e.racks),
    );
    note!(
        f.panels.len() == e.panels,
        format!("panels {} != {}", f.panels.len(), e.panels),
    );
    note!(
        f.switches
            .iter()
            .all(|s| e.radix.contains(&(s.tier.as_str(), s.ports.len()))),
        "switch radix".into(),
    );

    // Direct cables: every expected cable is realized by exactly one single-segment connection.
    let mut want: HashMap<&str, (&End, u64)> = HashMap::new();
    for c in &e.direct {
        if want.insert(&c.key, (&c.end, c.mm)).is_some() {
            note!(false, format!("formula uses {} twice", c.key));
        }
    }
    let mut endpoints: HashMap<&str, &Endpoint> = HashMap::new();
    for ep in &e.endpoints {
        endpoints.insert(&ep.nic, ep);
    }
    let mut matched_direct = 0usize;
    let mut matched_endpoints = 0usize;
    let mut seen_keys = BTreeSet::new();
    for c in &f.connections {
        let mm = c.length_nm.map_or(0, |l| l.nm() / 1_000_000);
        note!(
            c.positions == f.connections[0].positions
                && c.medium == fabric_model::CableMedium::Fiber,
            format!(
                "fiber of uniform width {}: {}",
                f.connections[0].positions, c.positions
            ),
        );
        let ends = [(&c.src_path, &c.dst_path), (&c.dst_path, &c.src_path)];
        if let Some(ep) = ends.iter().find_map(|(x, y)| {
            endpoints
                .get(x.as_str())
                .filter(|ep| match &ep.to {
                    End::Port(p) => p == *y,
                    End::Device(d) => device(y) == d,
                })
                .map(|ep| *ep)
        }) {
            matched_endpoints += 1;
            note!(
                c.segment_cable_ids.len() == 3,
                format!("endpoint {} is not three segments", ep.nic),
            );
            note!(
                mm == ep.segments.iter().sum::<u64>(),
                format!("endpoint {} length {mm}", ep.nic),
            );
            continue;
        }
        let hit = ends.iter().find(|(x, y)| match want.get(x.as_str()) {
            Some((End::Port(p), len)) => p == *y && *len == mm,
            Some((End::Device(d), len)) => device(y) == d && *len == mm,
            None => false,
        });
        match hit {
            Some((x, _)) => {
                matched_direct += 1;
                note!(
                    c.segment_cable_ids.len() == 1,
                    format!("{x} is not one segment"),
                );
                note!(seen_keys.insert((*x).clone()), format!("{x} cabled twice"));
            }
            None => note!(
                false,
                format!(
                    "no formula explains {} - {} ({mm} mm)",
                    c.src_path, c.dst_path
                ),
            ),
        }
    }
    note!(
        matched_direct == e.direct.len(),
        format!("direct cables {matched_direct} of {}", e.direct.len()),
    );
    note!(
        matched_endpoints == e.endpoints.len(),
        format!("endpoints {matched_endpoints} of {}", e.endpoints.len()),
    );
    note!(
        f.connections.len() == e.direct.len() + e.endpoints.len(),
        "connection count".into(),
    );
    bad.extend(port_use_violations(f));
    bad.extend(role_violations(f));
    bad.extend(placement_violations(f));
    bad.extend(rack_violations(f));
    bad.extend(panel_violations(f));
    if e.transceivers {
        bad.extend(transceiver_violations(f));
    }
    // Cable chains through the panels: continuity, segment lengths and panel faces.
    let (chain_bad, faces) = chain_analysis(f, view);
    bad.extend(chain_bad);
    let lengths: BTreeMap<String, u64> = view
        .cables
        .iter()
        .map(|c| {
            (
                c.id.to_string(),
                (c.length_m.unwrap_or(0.0) * 1000.0).round() as u64,
            )
        })
        .collect();
    for c in &f.connections {
        let Some(ep) = [&c.src_path, &c.dst_path]
            .into_iter()
            .find_map(|x| endpoints.get(x.as_str()))
        else {
            continue;
        };
        let mut got: Vec<u64> = c.segment_cable_ids.iter().map(|id| lengths[id]).collect();
        got.sort();
        let mut want = ep.segments.to_vec();
        want.sort();
        note!(
            got == want,
            format!("segments of {}: {got:?} != {want:?}", ep.nic),
        );
        if let Some(chain) = faces.get(&ends(c)) {
            let face = |panel: &(String, usize), index: usize| {
                chain.iter().any(|f| {
                    f.starts_with(&format!("{}/", panel.0))
                        && f[panel.0.len() + 1..].trim_start_matches(|c: char| c.is_alphabetic())
                            == index.to_string()
                })
            };
            if let Some(p) = &ep.compute_face {
                note!(
                    face(p, p.1),
                    format!("{} leaves the compute panel by the wrong face", ep.nic),
                );
            }
            if let Some(p) = &ep.switch_face {
                note!(
                    face(p, p.1),
                    format!("{} enters the switch panel by the wrong face", ep.nic),
                );
            }
        }
    }
    // Required reachability domains hold exactly the expected NICs.
    let domains: BTreeSet<BTreeSet<String>> = f
        .required_reachability_domains
        .values()
        .map(|m| m.iter().cloned().collect())
        .collect();
    let want_domains: BTreeSet<BTreeSet<String>> = e.domains.iter().cloned().collect();
    note!(
        domains == want_domains,
        format!(
            "reachability domains {} != {}",
            domains.len(),
            want_domains.len()
        ),
    );
    bad
}

/// Product graph distances between the sampled NICs against hops over the formula graph.
fn graph_violations(f: &FabricDef, e: &Expected) -> Vec<String> {
    let mut edges: Vec<(String, String)> = Vec::new();
    for c in &e.direct {
        let other = match &c.end {
            End::Port(p) => device(p).to_owned(),
            End::Device(d) => d.clone(),
        };
        edges.push((device(&c.key).to_owned(), other));
    }
    for ep in &e.endpoints {
        edges.push((
            ep.nic.clone(),
            match &ep.to {
                End::Port(p) => device(p).to_owned(),
                End::Device(d) => d.clone(),
            },
        ));
    }
    let hops = device_hops(&e.sample, &edges);
    distance_violations(f, &e.sample, &hops)
}

fn analyses(
    f: &FabricDef,
    view: &fabric_model::materialized::MaterializedView,
    e: &Expected,
) -> Vec<String> {
    let mut bad = structure_violations(f, view, e);
    bad.extend(graph_violations(f, e));
    bad
}
