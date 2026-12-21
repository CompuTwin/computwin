//! Passive continuity preserves physical cable segments without switch vertices.
use anyhow::{ensure, Context, Result};
use fabric_model::{ConnectionDef, PatchPanelDef, TrayPosition};
use fabric_verilog::{identity::escape, specification::ComponentKind};
use std::collections::{BTreeMap, BTreeSet};

/// Whether a bound specification is a module tray: a tray that states `module_positions`
/// (RT-ARCH-814 step 4b.3g). The panels below it are its modules.
pub(crate) fn is_module_tray(bound: &fabric_verilog::specification::BoundSpecification) -> bool {
    bound.specification.kind == ComponentKind::Tray && bound.facts.contains_key("module_positions")
}

/// The module tray that holds a panel: its path, its bound specification and the panel's 0-based
/// position among the tray's modules in instance order.
pub(crate) struct TrayModule<'a> {
    pub path: String,
    pub bound: &'a fabric_verilog::specification::BoundSpecification,
    pub position: u32,
}

/// The flat row of one panel that is rack inventory: shared by the flat lowering and the term
/// track (`path`, `rack_id` and the tray's path are spelled by the caller, absolute or relative to
/// an owner).
pub(crate) fn panel_def(
    catalog: &crate::verilog_harness::Catalog,
    path: &str,
    rack_id: String,
    tray: Option<TrayModule<'_>>,
    bound: &fabric_verilog::specification::BoundSpecification,
) -> Result<PatchPanelDef> {
    let panel = bound
        .specification
        .panel
        .as_ref()
        .context("physical panel requires explicit front/back terminals and passive wiring")?;
    let tray = tray
        .map(|tray| -> Result<_> {
            // A module has no rack height of its own: its tray carries it.
            ensure!(
                !bound.facts.contains_key("rack_units"),
                "panel {path} sits in tray {} and must not state rack_units; the tray carries the height",
                tray.path
            );
            let capacity = tray
                .bound
                .facts
                .get("module_positions")
                .and_then(|q| q.value)
                .with_context(|| {
                    format!("tray {} has no known module_positions", tray.path)
                })?;
            ensure!(
                u64::from(tray.position) < capacity,
                "tray {} holds at most {capacity} modules; panel {path} would be module {}",
                tray.path,
                u64::from(tray.position) + 1
            );
            Ok(TrayPosition {
                tray: tray.path,
                position: tray.position,
            })
        })
        .transpose()?;
    let projection = projection(catalog, path, bound, panel)?;
    if let Some(layout) = panel.row_layout {
        layout
            .validate(
                projection.front_ports.len().try_into()?,
                projection.back_ports.len().try_into()?,
                bound
                    .facts
                    .get("rack_units")
                    .and_then(|q| q.value)
                    .map(u32::try_from)
                    .transpose()?,
            )
            .map_err(anyhow::Error::msg)?;
    }
    Ok(PatchPanelDef {
        front_ports: Some(projection.front_ports),
        back_ports: Some(projection.back_ports),
        geometry: None,
        row_layout: panel.row_layout,
        id: path.to_owned(),
        rack_id,
        positions: projection.positions,
        connector_type: projection.connector,
        panel_type: bound.specification.id.clone(),
        label: None,
        position_3d: None,
        height_u: bound
            .facts
            .get("rack_units")
            .and_then(|q| q.value)
            .map(u32::try_from)
            .transpose()?,
        tray,
        part: crate::verilog::authored_device_part(&bound.specification),
        modules: panel
            .modules
            .iter()
            .map(|module| crate::verilog::authored_part(&module.part_number, module.quantity))
            .collect(),
        accessories: vec![],
        template: None,
        wiring: Some(projection.wiring),
        front_connector: projection.front_connector,
        back_connector: projection.back_connector,
        back_positions: projection.back_positions,
    })
}

/// The FabricDef projection of one bound panel part, shared by native lowering
/// and source-free reopen so a persisted panel must equal its immutable part.
struct Projection {
    front_ports: Vec<String>,
    back_ports: Vec<String>,
    positions: u32,
    connector: String,
    wiring: fabric_model::schema::WiringPattern,
    front_connector: Option<String>,
    back_connector: Option<String>,
    back_positions: Option<u32>,
}

fn projection(
    catalog: &crate::verilog_harness::Catalog,
    path: &str,
    bound: &fabric_verilog::specification::BoundSpecification,
    panel: &fabric_verilog::specification::PanelSpecification,
) -> Result<Projection> {
    // RT-ARCH-766: every panel spelling is an exact key of the design's catalog, optical or
    // electrical (RT-ARCH-799). Panel inventory runs before cable lowering, so the panel face
    // is the one reported.
    for terminal in &bound.specification.terminals {
        let Some(spelling) = terminal.connector.as_deref() else {
            continue;
        };
        crate::verilog_harness::authored_connector(catalog, path, &terminal.id, spelling)?;
    }
    // Lane continuity stays exact; the inventory counts whole connector faces.
    let front_faces =
        crate::verilog_lanes::panel_faces(catalog, &bound.specification, &panel.front)?;
    let back_faces = crate::verilog_lanes::panel_faces(catalog, &bound.specification, &panel.back)?;
    let connector = if bound.specification.lane_groups.is_empty() {
        bound.specification.terminals[0].connector.clone()
    } else {
        front_faces.first().map(|f| f.connector.to_owned())
    }
    .context("panel connector is missing")?;
    let uniform = |faces: &[crate::verilog_lanes::Face]| -> Result<Option<usize>> {
        let width = faces
            .first()
            .context("panel side has no faces")?
            .lanes
            .len();
        Ok(faces
            .iter()
            .all(|f| f.lanes.len() == width && f.connector == faces[0].connector)
            .then_some(width))
    };
    let mut wiring = serde_json::from_value(serde_json::to_value(&panel.wiring)?)?;
    let (mut front_connector, mut back_connector, mut back_positions) = (None, None, None);
    let mut connector = connector;
    match (uniform(&front_faces)?, uniform(&back_faces)?) {
        (Some(front_width), Some(back_width)) if front_width != back_width => {
            // Only a sequential fan-out has a native representation.
            ensure!(
                front_width % back_width == 0 && straight_through(panel)?,
                "panel {path} breakout requires straight-through lanes fanning one front face to whole back faces"
            );
            wiring = fabric_model::schema::WiringPattern::Structured(
                fabric_model::schema::WiringPatternStructured::Breakout {
                    ratio: format!("1:{}", front_width / back_width),
                },
            );
            front_connector = Some(front_faces[0].connector.to_owned());
            back_connector = Some(back_faces[0].connector.to_owned());
            back_positions = Some(back_faces.len().try_into()?);
        }
        (Some(width), Some(_))
            if width > 1
                && panel.wiring
                    != fabric_verilog::specification::PanelWiring::Named(
                        fabric_verilog::specification::PanelWiringName::StraightThrough,
                    ) =>
        {
            // RT-ARCH-180: the part maps terminals, but FabricDef wiring maps connector
            // positions. A mapping that moves every multi-lane face intact onto one face is a
            // face shuffle; one that moves lanes within or across faces is a lane shuffle
            // (RT-ARCH-814 step 4b.3c-vocab), kept exactly. Even an explicit identity needs
            // this lane-to-face projection; only the named shorthand already applies to
            // whole faces.
            let mapping = panel.mapping()?;
            let whole_faces = (0..front_faces.len())
                .map(|face| {
                    let first = mapping[face * width];
                    (first % width == 0
                        && (0..width).all(|lane| mapping[face * width + lane] == first + lane))
                    .then(|| u32::try_from(first / width))
                    .transpose()
                })
                .collect::<Result<Option<Vec<_>>, _>>()?;
            wiring = match whole_faces {
                Some(faces) => fabric_model::schema::WiringPattern::Structured(
                    fabric_model::schema::WiringPatternStructured::Shuffle { mapping: faces },
                ),
                None => fabric_model::schema::WiringPattern::Structured(
                    fabric_model::schema::WiringPatternStructured::LaneShuffle {
                        lanes: u32::try_from(width)?,
                        mapping: mapping
                            .iter()
                            .map(|lane| u32::try_from(*lane))
                            .collect::<Result<_, _>>()?,
                    },
                ),
            };
            (front_connector, back_connector) = side_connectors(&front_faces, &back_faces);
        }
        (Some(_), Some(_)) => {
            (front_connector, back_connector) = side_connectors(&front_faces, &back_faces);
        }
        _ => {
            // RT-ARCH-107: mixed faces need the ordered schedule contract.
            ensure!(
                straight_through(panel)?,
                "panel {path} mixes connector faces on one side; an ordered schedule requires straight-through lanes"
            );
            wiring = schedule(catalog, &path, &front_faces, &back_faces)?;
            connector = front_faces[0].connector.to_owned();
            back_positions = Some(back_faces.len().try_into()?);
        }
    }
    let face_ports = |faces: &[crate::verilog_lanes::Face]| -> Vec<String> {
        faces
            .iter()
            .map(|f| format!("{path}/{}", escape(f.id)))
            .collect()
    };
    Ok(Projection {
        front_ports: face_ports(&front_faces),
        back_ports: face_ports(&back_faces),
        positions: front_faces.len().try_into()?,
        connector,
        wiring,
        front_connector,
        back_connector,
        back_positions,
    })
}

/// Equal-width uniform sides: a lane-grouped conversion panel (LC to SN,
/// MPO-12 to MPO-8) records each side's connector, so lanes cross by
/// active-pair ordinal and each side's cables are checked against their own
/// type (RT-ARCH-766). Equal sides keep the scalar connector alone.
/// Ungrouped panels are uniform by specification, so only lane-grouped
/// sides can differ.
fn side_connectors(
    front: &[crate::verilog_lanes::Face],
    back: &[crate::verilog_lanes::Face],
) -> (Option<String>, Option<String>) {
    let (front, back) = (front[0].connector, back[0].connector);
    if front == back {
        (None, None)
    } else {
        (Some(front.to_owned()), Some(back.to_owned()))
    }
}

fn straight_through(panel: &fabric_verilog::specification::PanelSpecification) -> Result<bool> {
    // Representation support depends on the physical permutation, not whether
    // its author used the named shorthand or an explicit identity shuffle.
    Ok(panel
        .mapping()?
        .iter()
        .enumerate()
        .all(|(front, back)| front == *back))
}

/// Derive the ordered schedule of a straight-through panel from its authored
/// faces alone: each front face fans its lanes in order onto whole following
/// back faces. Faces that would split or merge across positions are rejected.
fn schedule(
    catalog: &crate::verilog_harness::Catalog,
    path: &str,
    front: &[crate::verilog_lanes::Face],
    back: &[crate::verilog_lanes::Face],
) -> Result<fabric_model::schema::WiringPattern> {
    let mut segments = Vec::with_capacity(front.len());
    let mut cursor = 0_usize;
    for (position, face) in front.iter().enumerate() {
        let start = cursor;
        let mut lanes = 0;
        while lanes < face.lanes.len() {
            let next = back.get(cursor).with_context(|| {
                format!(
                    "panel {path} front face {} has no whole back faces left",
                    face.id
                )
            })?;
            ensure!(
                next.connector == back[start].connector,
                "panel {path} front face {} fans out to mixed back connector profiles",
                face.id
            );
            lanes += next.lanes.len();
            cursor += 1;
        }
        ensure!(
            lanes == face.lanes.len(),
            "panel {path} front face {} does not end on a whole back face",
            face.id
        );
        segments.push(fabric_model::schema::PanelScheduleSegment {
            front_position: position.try_into()?,
            front_connector: face.connector.to_owned(),
            back_start: start.try_into()?,
            back_positions: (cursor - start).try_into()?,
            back_connector: back[start].connector.to_owned(),
        });
    }
    ensure!(
        cursor == back.len(),
        "panel {path} back faces outnumber its front lanes"
    );
    let wiring = fabric_model::schema::WiringPattern::Structured(
        fabric_model::schema::WiringPatternStructured::Schedule {
            format: fabric_model::schema::PANEL_SCHEDULE_FORMAT.into(),
            segments,
        },
    );
    wiring
        .validate(front.len().try_into()?, back.len().try_into()?)
        .with_context(|| format!("panel {path} ordered schedule"))?;
    fabric_model::schema::validate_panel_schedule_profiles(
        wiring.schedule().context("ordered schedule")?,
        catalog.profiles(),
    )
    .with_context(|| format!("panel {path} ordered schedule"))?;
    Ok(wiring)
}

/// What the flat lowering checks while it composes a passive path and the term track does not
/// (constraint selection of the cable modes and the agreement of the selected modes): the walk
/// calls `path` with the cable ids of each path before building it, and `segment` per cable id in
/// path order. The structure of the composition is [`compose_paths`] on both tracks.
pub(crate) trait PathChecks {
    /// The check of the path number `ordinal` (in walk order); called in that order. `paths` has
    /// the cable ids of every path the walk found, by ordinal (`None` where a segment has no
    /// authored cable identity: that failure comes at the path's place in the order): a check
    /// that reads nothing the earlier paths write may make its choices for a batch of the paths
    /// that follow side by side, when it is first asked for the first of them.
    fn path(
        &mut self,
        ordinal: usize,
        cable_ids: &[String],
        paths: &[Option<&[String]>],
    ) -> Result<()>;
    fn segment(&mut self, id: &str) -> Result<()>;
}

/// The words of the flat composition's path checks, shared with the term track's `Paths`.
pub(crate) const STRAND_MEDIUM_MESSAGE: &str = "passive path changes strand count or cable medium";
pub(crate) const CLOSED_LOOP_MESSAGE: &str = "closed passive cable loop has no device endpoint";

/// No extra check: the term track composes structure only.
pub(crate) struct NoPathChecks;

impl PathChecks for NoPathChecks {
    fn path(&mut self, _: usize, _: &[String], _: &[Option<&[String]>]) -> Result<()> {
        Ok(())
    }
    fn segment(&mut self, _: &str) -> Result<()> {
        Ok(())
    }
}

struct Walked<'s> {
    start: &'s str,
    end: String,
    indices: Vec<usize>,
}

/// The cable segments of the flat lowering, one connection per cable lane, composed along panel
/// continuity into one connection per lane path (RT-ARCH-814 step 4b.5b-1: the one algorithm of
/// both tracks). Segments incident on a continuity endpoint are pulled out and the others keep
/// their order; a path starts at the first endpoint in natural path order that is no continuity
/// endpoint; the composed rows come after the others, in start order. `continuity` maps each
/// front and back lane endpoint to the other.
pub(crate) fn compose_paths(
    connections: Vec<ConnectionDef>,
    continuity: &BTreeMap<String, String>,
    open_ends: &BTreeSet<String>,
    checks: &mut dyn PathChecks,
) -> Result<Vec<ConnectionDef>> {
    if continuity.is_empty() {
        return Ok(connections);
    }
    let index_span = fabric_model::stage_timing::span("compose.index");
    let (segments, mut out): (Vec<_>, Vec<_>) = connections.into_iter().partition(|segment| {
        continuity.contains_key(&segment.src_path) || continuity.contains_key(&segment.dst_path)
    });
    // A design may contain other passive connection models (for example, cable
    // assembly legs) alongside panels. Only segments incident on an authored
    // panel-continuity endpoint participate in panel path composition.
    let mut at = BTreeMap::new();
    for (index, segment) in segments.iter().enumerate() {
        for endpoint in [&segment.src_path, &segment.dst_path] {
            ensure!(
                at.insert(endpoint.as_str(), index).is_none(),
                "passive cable path branches at {endpoint}"
            );
        }
    }
    drop(index_span);
    // The walk finds every path first (it reads the segments only). Its failure is kept for its
    // place in the order: after the checks and the rows of the paths before it.
    let mut visited = BTreeSet::new();
    let mut walked: Vec<Walked> = Vec::new();
    let mut walk_error = None;
    let walk_span = fabric_model::stage_timing::span("compose.walk");
    // The starts are visited in natural path order (RT-ARCH-1020): the first fault is the same on
    // the term track, which orders by the same comparator.
    let mut starts: Vec<(&&str, &usize)> = at.iter().collect();
    starts.sort_by(|a, b| fabric_model::path_order::compare_paths(a.0, b.0));
    'paths: for (start, &first) in starts {
        if continuity.contains_key(*start) || visited.contains(&first) {
            continue;
        }
        let mut endpoint = (*start).to_owned();
        let mut indices = Vec::new();
        let mut open = false;
        loop {
            let Some(&index) = at.get(endpoint.as_str()) else {
                // An unpopulated lane of a plug: the path ends there and is no link (RT-ARCH-1000).
                if open_ends.contains(&endpoint) {
                    open = true;
                    break;
                }
                walk_error = Some(anyhow::anyhow!(
                    "dangling passive cable path at {endpoint}; connect the mapped panel face"
                ));
                break 'paths;
            };
            if !visited.insert(index) {
                walk_error = Some(anyhow::anyhow!(
                    "loop or branch in passive cable path at {endpoint}"
                ));
                break 'paths;
            }
            indices.push(index);
            let segment = &segments[index];
            endpoint = if segment.src_path == endpoint {
                segment.dst_path.clone()
            } else {
                segment.src_path.clone()
            };
            if let Some(next) = continuity.get(&endpoint) {
                endpoint = next.clone();
            } else {
                break;
            }
        }
        if !open {
            walked.push(Walked {
                start,
                end: endpoint,
                indices,
            });
        }
    }
    drop(walk_span);
    append_walked_paths(&segments, walked, &mut out, checks)?;
    if let Some(error) = walk_error {
        return Err(error);
    }
    ensure!(visited.len() == segments.len(), "{CLOSED_LOOP_MESSAGE}");
    Ok(out)
}

/// Use the witnessed typed lanes only after proving they partition the
/// same passive segment graph. Any unproved incidence retains the old walk.
pub(crate) fn compose_witnessed_paths(
    segments: &[ConnectionDef],
    continuity: &BTreeMap<String, String>,
    routes: Vec<Vec<(usize, bool)>>,
) -> Option<Result<Vec<ConnectionDef>>> {
    use std::collections::HashSet;

    let mut endpoints_seen = HashSet::new();
    let mut seen = vec![false; segments.len()];
    let mut direct = Vec::new();
    for (index, row) in segments.iter().enumerate() {
        if continuity.contains_key(&row.src_path) || continuity.contains_key(&row.dst_path) {
            if !endpoints_seen.insert(row.src_path.as_str())
                || !endpoints_seen.insert(row.dst_path.as_str())
            {
                return None;
            }
        } else {
            seen[index] = true;
            direct.push(row.clone());
        }
    }
    let endpoints = |index: usize, reverse: bool| {
        let segment = segments.get(index)?;
        Some(if reverse {
            (segment.dst_path.as_str(), segment.src_path.as_str())
        } else {
            (segment.src_path.as_str(), segment.dst_path.as_str())
        })
    };
    let cmp =
        |a: &str, b: &str| fabric_model::path_order::compare_paths(a, b).then_with(|| a.cmp(b));
    let mut walked = Vec::new();
    for route in routes {
        let &(first, flip) = route.first()?;
        let (start, _) = endpoints(first, flip)?;
        if route.len() == 1 && seen[first] {
            continue;
        }
        if continuity.contains_key(start) {
            return None;
        }
        let mut partner = None;
        let mut indices = Vec::with_capacity(route.len());
        let mut end = start;
        for (ordinal, (row, flip)) in route.into_iter().enumerate() {
            let (near, far) = endpoints(row, flip)?;
            if seen[row]
                || (ordinal != 0
                    && (partner != Some(near)
                        || continuity.get(near).map(String::as_str) != Some(end)))
            {
                return None;
            }
            seen[row] = true;
            indices.push(row);
            end = far;
            partner = continuity.get(far).map(String::as_str);
        }
        if partner.is_some() {
            return None;
        }
        if cmp(start, end).is_gt() {
            indices.reverse();
            walked.push(Walked {
                start: end,
                end: start.to_owned(),
                indices,
            });
        } else {
            walked.push(Walked {
                start,
                end: end.to_owned(),
                indices,
            });
        }
    }
    if seen.into_iter().any(|used| !used) {
        return None;
    }
    walked.sort_by(|a, b| cmp(a.start, b.start));
    let result =
        append_walked_paths(segments, walked, &mut direct, &mut NoPathChecks).map(|()| direct);
    Some(result)
}

fn append_walked_paths(
    segments: &[ConnectionDef],
    walked: Vec<Walked<'_>>,
    out: &mut Vec<ConnectionDef>,
    checks: &mut dyn PathChecks,
) -> Result<()> {
    // `None`: a segment of the path has no authored cable identity (its failure is the path's).
    let cable_ids: Vec<Option<Vec<String>>> = walked
        .iter()
        .map(|path| {
            path.indices
                .iter()
                .map(|&index| segments[index].cable_name.clone())
                .collect::<Option<Vec<_>>>()
        })
        .collect();
    let path_ids: Vec<Option<&[String]>> = cable_ids.iter().map(Option::as_deref).collect();
    for (ordinal, path) in walked.into_iter().enumerate() {
        let cable_ids =
            path_ids[ordinal].context("passive segment lacks authored cable identity")?;
        let Walked {
            start,
            end: endpoint,
            indices,
        } = path;
        let check_span = fabric_model::stage_timing::span("compose.check_path");
        checks.path(ordinal, cable_ids, &path_ids)?;
        drop(check_span);
        let _row_span = fabric_model::stage_timing::span("compose.row");
        let first = &segments[indices[0]];
        let mut combined: ConnectionDef = first.clone();
        combined.src_path = start.to_owned();
        combined.dst_path = endpoint;
        combined.segment_cable_ids.clear();
        // RT-ARCH-794: one unknown segment makes the path length unknown.
        let mut total = fabric_model::Length::ZERO;
        let mut unknown_segments: Vec<String> = Vec::new();
        for index in indices {
            let segment = &segments[index];
            ensure!(
                segment.positions == first.positions && segment.medium == first.medium,
                "{STRAND_MEDIUM_MESSAGE}"
            );
            let id = segment
                .cable_name
                .as_ref()
                .context("passive segment lacks authored cable identity")?;
            checks.segment(id)?;
            match (segment.length_nm, &segment.length_unknown) {
                (Some(length), _) => {
                    total = total
                        .checked_add(length)
                        .context("passive cable path length exceeds native range")?;
                }
                (None, reason) => unknown_segments
                    .push(format!("{id} ({})", reason.as_deref().unwrap_or("unknown"))),
            }
            combined.segment_cable_ids.push(id.clone());
        }
        if unknown_segments.is_empty() {
            combined.length_nm = Some(total);
            combined.length_unknown = None;
        } else {
            combined.length_nm = None;
            combined.length_unknown = Some(format!(
                "segment length unknown: {}",
                unknown_segments.join("; ")
            ));
        }
        if combined.segment_cable_ids.len() > 1 {
            // The individual identities remain in segment_cable_ids and connectors.
            combined.cable_name = None;
            // A type is one cable's; a path of several cables has none (RT-ARCH-817).
            combined.polarity = None;
        }
        out.push(combined);
    }
    Ok(())
}

#[cfg(test)]
mod compose_order_tests {
    use super::*;

    fn segment(name: Option<&str>, src: &str, dst: &str) -> ConnectionDef {
        ConnectionDef {
            src_path: src.into(),
            dst_path: dst.into(),
            positions: 1,
            length_nm: Some(fabric_model::Length::ZERO),
            length_unknown: None,
            cable_name: name.map(str::to_owned),
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: fabric_model::CableMedium::Fiber,
            mate_key: None,
            polarity: None,
        }
    }

    fn continuity(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .flat_map(|(a, b)| {
                [
                    ((*a).to_owned(), (*b).to_owned()),
                    ((*b).to_owned(), (*a).to_owned()),
                ]
            })
            .collect()
    }

    /// Records every call, and fails the path numbered `fail` when told to.
    #[derive(Default)]
    struct Recorder {
        log: Vec<String>,
        fail: Option<usize>,
    }

    impl PathChecks for Recorder {
        fn path(
            &mut self,
            ordinal: usize,
            ids: &[String],
            paths: &[Option<&[String]>],
        ) -> Result<()> {
            if ordinal == 0 {
                self.log.push(format!("paths {paths:?}"));
            }
            self.log.push(format!("path {ordinal} {ids:?}"));
            ensure!(self.fail != Some(ordinal), "check failed on path {ordinal}");
            Ok(())
        }
        fn segment(&mut self, id: &str) -> Result<()> {
            self.log.push(format!("segment {id}"));
            Ok(())
        }
    }

    fn two_paths() -> Vec<ConnectionDef> {
        vec![
            segment(Some("a"), "n1/x", "p/f0"),
            segment(Some("b"), "p/b0", "n2/y"),
            segment(Some("c"), "n3/x", "p/f1"),
            segment(Some("d"), "p/b1", "n4/y"),
        ]
    }

    #[test]
    fn witnessed_segments_keep_direct_and_natural_order_and_refuse_unproved_branches() {
        let mut rows = two_paths();
        rows.push(segment(Some("direct"), "z21/a", "z1/b"));
        let panel = continuity(&[("p/f0", "p/b0"), ("p/f1", "p/b1")]);
        let reversed_routes = vec![vec![(3, true), (2, true)], vec![(1, true), (0, true)]];
        let ordinary =
            compose_paths(rows.clone(), &panel, &BTreeSet::new(), &mut NoPathChecks).unwrap();
        let witnessed = compose_witnessed_paths(&rows, &panel, reversed_routes.clone())
            .unwrap()
            .unwrap();
        assert_eq!(
            serde_json::to_vec(&ordinary).unwrap(),
            serde_json::to_vec(&witnessed).unwrap()
        );
        assert_eq!(witnessed[0].cable_name.as_deref(), Some("direct"));

        assert!(compose_witnessed_paths(&rows, &panel, reversed_routes[..1].to_vec()).is_none());
        let mut asymmetric = panel.clone();
        asymmetric.insert("p/f0".to_string(), "p/b1".to_string());
        assert!(compose_witnessed_paths(&rows, &asymmetric, reversed_routes.clone()).is_none());

        rows[3].medium = fabric_model::CableMedium::Copper;
        let before =
            compose_paths(rows.clone(), &panel, &BTreeSet::new(), &mut NoPathChecks).unwrap_err();
        let exact = compose_witnessed_paths(&rows, &panel, reversed_routes)
            .unwrap()
            .unwrap_err();
        assert_eq!(exact.to_string(), before.to_string());
    }

    #[test]
    fn every_path_is_listed_at_the_first_check_and_checked_in_walk_order() {
        let mut checks = Recorder::default();
        let rows = compose_paths(
            two_paths(),
            &continuity(&[("p/f0", "p/b0"), ("p/f1", "p/b1")]),
            &BTreeSet::new(),
            &mut checks,
        )
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            checks.log,
            [
                r#"paths [Some(["a", "b"]), Some(["c", "d"])]"#,
                r#"path 0 ["a", "b"]"#,
                "segment a",
                "segment b",
                r#"path 1 ["c", "d"]"#,
                "segment c",
                "segment d",
            ]
        );
    }

    #[test]
    fn a_failing_check_stops_before_the_later_paths_as_the_serial_walk_did() {
        let mut checks = Recorder {
            fail: Some(0),
            ..Default::default()
        };
        let error = compose_paths(
            two_paths(),
            &continuity(&[("p/f0", "p/b0"), ("p/f1", "p/b1")]),
            &BTreeSet::new(),
            &mut checks,
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "check failed on path 0");
        assert_eq!(checks.log.len(), 2, "{:?}", checks.log);
    }

    #[test]
    fn a_dangling_path_is_reported_after_the_checks_of_the_paths_before_it() {
        let mut connections = two_paths();
        // The second path ends on a continuity endpoint no segment meets.
        connections[3] = segment(Some("d"), "p/zz", "n4/y");
        let mut checks = Recorder::default();
        let error = compose_paths(
            connections,
            &continuity(&[("p/f0", "p/b0"), ("p/f1", "p/b1"), ("p/zz", "p/b1")]),
            &BTreeSet::new(),
            &mut checks,
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .starts_with("dangling passive cable path at"),
            "{error:#}"
        );
        assert!(
            checks.log.iter().any(|line| line.starts_with("path 0 ")),
            "{:?}",
            checks.log
        );
        assert!(
            !checks.log.iter().any(|line| line.starts_with("path 1 ")),
            "{:?}",
            checks.log
        );
    }

    #[test]
    fn a_segment_without_a_cable_identity_fails_at_its_path_after_the_earlier_checks() {
        let mut connections = two_paths();
        connections[3].cable_name = None;
        let mut checks = Recorder::default();
        let error = compose_paths(
            connections,
            &continuity(&[("p/f0", "p/b0"), ("p/f1", "p/b1")]),
            &BTreeSet::new(),
            &mut checks,
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "passive segment lacks authored cable identity"
        );
        assert_eq!(checks.log[0], r#"paths [Some(["a", "b"]), None]"#);
        assert!(checks.log.iter().any(|line| line.starts_with("path 0 ")));
        assert!(!checks.log.iter().any(|line| line.starts_with("path 1 ")));
    }
}
