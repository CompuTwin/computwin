// Shared analysis helpers for tests that verify a built design against formulas of its own
// parameters instead of a saved expansion (RT-ARCH-809). Include with
// `include!("support/topology_analysis.rs");` from a test module.
#[allow(dead_code)]
mod topo {
    use fabric_model::FabricDef;
    use std::collections::{BTreeMap, BTreeSet, VecDeque};

    /// A port path as (device path, port name).
    pub fn split(port: &str) -> (&str, &str) {
        port.rsplit_once('/').unwrap()
    }

    /// A connection's endpoints as a sorted pair.
    pub fn ends(c: &fabric_model::ConnectionDef) -> (String, String) {
        let mut e = [c.src_path.clone(), c.dst_path.clone()];
        e.sort();
        let [a, b] = e;
        (a, b)
    }

    /// The connections as a multiset of sorted endpoint pairs.
    pub fn link_set(f: &FabricDef) -> BTreeMap<(String, String), usize> {
        let mut m = BTreeMap::new();
        for c in &f.connections {
            *m.entry(ends(c)).or_default() += 1;
        }
        m
    }

    /// The mutation that rotating-tier port checks must catch: two of the connections `of` (indices
    /// into `f.connections`) whose `dst_path` ports are on one device trade those ports. The
    /// device-level wiring is unchanged; only the exact destination ports are wrong. `None` when
    /// no device has two such connections.
    pub fn same_device_port_swap(f: &FabricDef, of: &[usize]) -> Option<FabricDef> {
        for (n, &a) in of.iter().enumerate() {
            let (da, pa) = split(&f.connections[a].dst_path);
            for &b in &of[n + 1..] {
                let (db, pb) = split(&f.connections[b].dst_path);
                if da == db && pa != pb {
                    let mut m = f.clone();
                    let (x, y) = (
                        m.connections[a].dst_path.clone(),
                        m.connections[b].dst_path.clone(),
                    );
                    m.connections[a].dst_path = y;
                    m.connections[b].dst_path = x;
                    return Some(m);
                }
            }
        }
        None
    }

    pub fn sorted_pair(a: String, b: String) -> (String, String) {
        if a < b {
            (a, b)
        } else {
            (b, a)
        }
    }

    /// Violations common to every wired design: no port cabled twice, every cabled port belongs
    /// to a device, every device port cabled.
    pub fn port_use_violations(f: &FabricDef) -> Vec<String> {
        let mut bad = Vec::new();
        let mut used = BTreeMap::<&str, usize>::new();
        for c in &f.connections {
            *used.entry(&c.src_path).or_default() += 1;
            *used.entry(&c.dst_path).or_default() += 1;
        }
        if !used.values().all(|n| *n == 1) {
            bad.push("a port is cabled twice".to_owned());
        }
        let device_ports: BTreeSet<&str> = f
            .computes
            .iter()
            .flat_map(|d| d.ports.iter().map(|p| p.path.as_str()))
            .chain(
                f.switches
                    .iter()
                    .flat_map(|d| d.ports.iter().map(|p| p.path.as_str())),
            )
            .collect();
        if !used.keys().all(|p| device_ports.contains(p)) {
            bad.push("cable on a non-device port".to_owned());
        }
        bad
    }

    /// Placements: every device sits in a rack of the design at its own height, and devices and
    /// passive panels share a rack's units without overlap.
    pub fn placement_violations(f: &FabricDef) -> Vec<String> {
        let mut bad = Vec::new();
        let racks: BTreeSet<&str> = f.racks.iter().map(|r| r.id.as_str()).collect();
        for (path, height) in f
            .computes
            .iter()
            .map(|d| (d.path.as_str(), d.height_u))
            .chain(f.switches.iter().map(|d| (d.path.as_str(), d.height_u)))
        {
            match f.device_rack_placements.get(path) {
                Some(p)
                    if racks.contains(p.rack_path.as_str())
                        && path.starts_with(&format!("{}/", p.rack_path))
                        && Some(p.height_u) == height.or(Some(p.height_u)) => {}
                other => bad.push(format!("placement of {path}: {other:?}")),
            }
        }
        let mut by_rack: BTreeMap<&str, Vec<(u32, u32)>> = BTreeMap::new();
        for p in f.device_rack_placements.values() {
            by_rack
                .entry(&p.rack_path)
                .or_default()
                .push((p.start_u, p.start_u + p.height_u));
        }
        for (rack, mut spans) in by_rack {
            spans.sort();
            if !spans.windows(2).all(|w| w[0].1 <= w[1].0) {
                bad.push(format!("overlap in {rack}"));
            }
        }
        bad
    }

    /// Hop distances (in links) from every node in `hosts` to every other, over the undirected
    /// device graph given by `edges` between device names. Unreachable is `usize::MAX`.
    pub fn device_hops(hosts: &[String], edges: &[(String, String)]) -> Vec<Vec<usize>> {
        let mut id = BTreeMap::<&str, usize>::new();
        for (a, b) in edges {
            for n in [a.as_str(), b.as_str()] {
                let next = id.len();
                id.entry(n).or_insert(next);
            }
        }
        for h in hosts {
            let next = id.len();
            id.entry(h.as_str()).or_insert(next);
        }
        let mut adj = vec![Vec::new(); id.len()];
        for (a, b) in edges {
            let (x, y) = (id[a.as_str()], id[b.as_str()]);
            adj[x].push(y);
            adj[y].push(x);
        }
        hosts
            .iter()
            .map(|h| {
                let start = id[h.as_str()];
                let mut dist = vec![usize::MAX; id.len()];
                dist[start] = 0;
                let mut queue = VecDeque::from([start]);
                while let Some(v) = queue.pop_front() {
                    for &w in &adj[v] {
                        if dist[w] == usize::MAX {
                            dist[w] = dist[v] + 1;
                            queue.push_back(w);
                        }
                    }
                }
                hosts.iter().map(|o| dist[id[o.as_str()]]).collect()
            })
            .collect()
    }

    pub fn lower(f: &FabricDef) -> Result<(tempfile::TempDir, fabric_graph::FabricGraph), String> {
        use fabric_graph::EdgeSink;
        let out = tempfile::tempdir().unwrap();
        let count = fabric_engine::graph_lowering_cardinality(f).map_err(|e| e.to_string())?;
        let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
            out.path(),
            fabric_graph::TopologyMetadata {
                name: f.name.clone(),
                num_vertices: count.num_vertices,
                estimated_edges: count.num_edges,
            },
            count.num_cables,
        )
        .map_err(|e| e.to_string())?;
        let scope =
            fabric_engine::native_reachability_scope_contract(f).map_err(|e| e.to_string())?;
        fabric_engine::lower_fabric_to_graph(f, scope, &mut builder).map_err(|e| e.to_string())?;
        builder.finish().map_err(|e| e.to_string())?;
        let graph = fabric_graph::FabricGraph::open(out.path()).map_err(|e| e.to_string())?;
        Ok((out, graph))
    }

    /// The product graph's shortest-path distances between host ports must agree with the formula
    /// graph's hop counts: reachability identical, and graph distance an affine function of hops
    /// (`d = base + step * (hops - hops_min)`), fitted on the two shortest levels and required of
    /// every pair. Hosts are `(port path)`; `hops[i][j]` are device hops from the formulas.
    pub fn distance_violations(
        f: &FabricDef,
        hosts: &[String],
        hops: &[Vec<usize>],
    ) -> Vec<String> {
        let (_keep, graph) = match lower(f) {
            Ok(g) => g,
            Err(e) => return vec![format!("graph lowering: {e}")],
        };
        let mut dist = Vec::new();
        for h in hosts {
            let Some(v) = graph.vertex_by_path(h) else {
                return vec![format!("no vertex for {h}")];
            };
            let r = fabric_analysis::reachability::bfs_reachable_with_distances(
                &graph,
                v.index(),
                &fabric_graph::FailureSet::new(),
            );
            let d = r.distances.unwrap();
            dist.push(
                hosts
                    .iter()
                    .map(|o| d[graph.vertex_by_path(o).unwrap().index() as usize])
                    .collect::<Vec<_>>(),
            );
        }
        distance_fit_violations(hosts.len(), hops, &dist)
    }

    /// The comparison of [`distance_violations`] given the distances `dist[i][j]` between the
    /// `n` hosts, however obtained (the lowered graph, or composed from a skeleton): reachability
    /// identical to the formula hops, one distance for each hop count, and the distances an
    /// affine function of the hops.
    pub fn distance_fit_violations(n: usize, hops: &[Vec<usize>], dist: &[Vec<u32>]) -> Vec<String> {
        let mut level: BTreeMap<usize, u32> = BTreeMap::new();
        let mut bad = Vec::new();
        for i in 0..n {
            for j in 0..n {
                if i == j {
                    continue;
                }
                let (h, d) = (hops[i][j], dist[i][j]);
                if (h == usize::MAX) != (d == u32::MAX) {
                    bad.push(format!("reachability {i}->{j}"));
                    return bad;
                }
                if h == usize::MAX {
                    continue;
                }
                if let Some(prev) = level.insert(h, d) {
                    if prev != d {
                        bad.push(format!(
                            "distance for {h} hops is not unique: {prev} vs {d}"
                        ));
                        return bad;
                    }
                }
            }
        }
        let mut levels = level.iter();
        if let (Some((h0, d0)), Some((h1, d1))) = (levels.next(), levels.next()) {
            let (dh, dd) = ((*h1 - *h0) as i64, i64::from(*d1) - i64::from(*d0));
            if dd % dh != 0 || dd <= 0 {
                bad.push("distance step".to_owned());
            }
            let step = dd / dh;
            for (h, d) in &level {
                if i64::from(*d) != i64::from(*d0) + step * (*h as i64 - *h0 as i64) {
                    bad.push(format!("{h} hops -> distance {d} breaks the affine fit"));
                }
            }
        }
        bad
    }

    /// One installed transceiver per device port, bound to that port, none elsewhere.
    pub fn transceiver_violations(f: &FabricDef) -> Vec<String> {
        let ports: BTreeSet<&str> = f
            .computes
            .iter()
            .flat_map(|d| d.ports.iter().map(|p| p.path.as_str()))
            .chain(
                f.switches
                    .iter()
                    .flat_map(|d| d.ports.iter().map(|p| p.path.as_str())),
            )
            .collect();
        let bound: Vec<&str> = f
            .transceivers
            .iter()
            .map(|t| t.bind_port.as_str())
            .collect();
        let unique: BTreeSet<&str> = bound.iter().copied().collect();
        let mut bad = Vec::new();
        if unique.len() != bound.len() {
            bad.push("a port has two transceivers".to_owned());
        }
        if unique != ports {
            bad.push(format!(
                "transceivers cover {} ports of {}",
                unique.len(),
                ports.len()
            ));
        }
        bad
    }

    /// Racks: every rack has a position, no two share one, and each belongs to a row of the
    /// hierarchy when it names one.
    pub fn rack_violations(f: &FabricDef) -> Vec<String> {
        let mut bad = Vec::new();
        let mut seen = BTreeSet::new();
        let nodes: BTreeSet<&str> = f.graph_hierarchy.iter().map(|n| n.path.as_str()).collect();
        for r in &f.racks {
            match &r.position_3d {
                Some(p) => {
                    let key = [p.x, p.y, p.z].map(|v| (v * 1e6).round() as i64);
                    if !seen.insert(key) {
                        bad.push(format!("rack {} shares a position", r.id));
                    }
                }
                None => bad.push(format!("rack {} has no position", r.id)),
            }
            if let Some(row) = &r.row {
                if !nodes.contains(row.as_str()) {
                    bad.push(format!("rack {} names unknown row {row}", r.id));
                }
            }
        }
        bad
    }

    /// Panels: the declared face lists are exactly `positions` long, named `<id>/<front>{i}` and
    /// `<id>/<back>{i}` (`f`/`b` or `front`/`back`), and the panel sits in its rack.
    pub fn panel_violations(f: &FabricDef) -> Vec<String> {
        let mut bad = Vec::new();
        for p in &f.panels {
            let short = p
                .front_ports
                .as_ref()
                .is_some_and(|v| v.first().is_some_and(|n| n.ends_with("/f0")));
            let (fp, bp) = if short { ("f", "b") } else { ("front", "back") };
            let faces = |side: &str| {
                (0..p.positions)
                    .map(|i| format!("{}/{side}{i}", p.id))
                    .collect::<Vec<_>>()
            };
            if p.front_ports.as_ref() != Some(&faces(fp))
                || p.back_ports.as_ref() != Some(&faces(bp))
            {
                bad.push(format!("panel {} faces", p.id));
            }
            match f.device_rack_placements.get(&p.id) {
                Some(pl) if pl.rack_path == p.rack_id && Some(pl.height_u) == p.height_u => {}
                other => bad.push(format!("panel {} placement {other:?}", p.id)),
            }
        }
        bad
    }

    /// Endpoint roles: every computer port faces up, every switch port is a fabric port.
    pub fn role_violations(f: &FabricDef) -> Vec<String> {
        use fabric_model::PortDirection;
        let mut bad = Vec::new();
        if !f
            .computes
            .iter()
            .flat_map(|d| &d.ports)
            .all(|p| p.direction == PortDirection::Up)
        {
            bad.push("computer port roles".to_owned());
        }
        if !f
            .switches
            .iter()
            .flat_map(|d| &d.ports)
            .all(|p| p.direction == PortDirection::Fabric)
        {
            bad.push("switch port roles".to_owned());
        }
        bad
    }

    /// The panel face a face passes straight through to (front `i` to back `i` and back).
    fn opposite(face: &str) -> Option<String> {
        for (a, b) in [
            ("/front", "/back"),
            ("/back", "/front"),
            ("/f", "/b"),
            ("/b", "/f"),
        ] {
            if let Some((head, index)) = face.rsplit_once(a) {
                if !index.is_empty() && index.bytes().all(|c| c.is_ascii_digit()) {
                    return Some(format!("{head}{b}{index}"));
                }
            }
        }
        None
    }

    /// Cable-chain continuity: each logical connection's physical cables form one unbroken chain
    /// from its source port to its destination port, entering and leaving every patch panel
    /// through the same face number, and no cable is left over or used twice. Returns the
    /// violations and, per connection (sorted endpoint pair), the panel faces along its chain.
    pub fn chain_analysis(
        f: &FabricDef,
        view: &fabric_model::materialized::MaterializedView,
    ) -> (Vec<String>, BTreeMap<(String, String), Vec<String>>) {
        let bind: BTreeMap<String, String> = view
            .connectors
            .iter()
            .map(|c| {
                (
                    c.id.to_string(),
                    c.bind_port.clone().unwrap_or_else(|| c.id.to_string()),
                )
            })
            .collect();
        let cable: BTreeMap<String, (String, String)> = view
            .cables
            .iter()
            .map(|c| {
                (
                    c.id.to_string(),
                    (
                        bind[&c.connector_a.to_string()].clone(),
                        bind[&c.connector_b.to_string()].clone(),
                    ),
                )
            })
            .collect();
        let mut bad = Vec::new();
        let mut faces = BTreeMap::new();
        let mut used = BTreeSet::new();
        for c in &f.connections {
            let mut at = c.src_path.clone();
            let mut seen = Vec::new();
            let mut left: Vec<&String> = c.segment_cable_ids.iter().collect();
            while at != c.dst_path {
                let Some(i) = left.iter().position(|id| {
                    cable
                        .get(id.as_str())
                        .is_some_and(|(a, b)| *a == at || *b == at)
                }) else {
                    bad.push(format!("chain of {} breaks at {at}", c.src_path));
                    break;
                };
                let id = left.remove(i);
                if !used.insert(id.clone()) {
                    bad.push(format!("cable {id} used twice"));
                }
                let (a, b) = &cable[id.as_str()];
                let next = if *a == at { b } else { a };
                match opposite(next) {
                    Some(through) => {
                        seen.push(next.clone());
                        seen.push(through.clone());
                        at = through;
                    }
                    None => at = next.clone(),
                }
            }
            if !left.is_empty() {
                bad.push(format!("chain of {} leaves cables unused", c.src_path));
            }
            faces.insert(ends(c), seen);
        }
        if used.len() != cable.len() {
            bad.push(format!(
                "{} cables belong to no connection",
                cable.len() - used.len()
            ));
        }
        (bad, faces)
    }
}
