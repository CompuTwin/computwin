#![cfg(feature = "verilog")]
//! RT-ARCH-820 stage a: `RT_ORIENTATION_AXES`, a placement frame that turns in three dimensions.
//!
//! Oracle: the 32 faces of a truncated icosahedron (a buckyball) of edge `a = 81300` mm, from the
//! closed forms of RT-ARCH-820. The face normals are the cyclic permutations of `(0, +-1, +-phi)`
//! (12 pentagons) and `(+-1, +-1, +-1)` with the cyclic permutations of `(0, +-phi, +-(phi - 1))`
//! (20 hexagons); the distance of a face plane from the centre is
//!   hexagon  `a (3 sqrt 3 + sqrt 15) / 4`,   pentagon  `a sqrt((125 + 41 sqrt 5) / 10) / 2`.
//! A pod sits at the face centre with its `+y` along the outward normal and its `+x` in the face
//! (`(1, 0, 0)` for `(0, 1, phi)` and `(0, phi, phi - 1)`, `(1, -1, 0)` for `(1, 1, 1)`, the same
//! sign changes and cyclic permutation applied to both vectors for the others); `+z` is `x cross
//! y`. Everything here is computed in this file, from those statements alone, with `f64` (the
//! tolerances are stated by formula): the program under test uses integers only.
#[path = "support/hyperscale_closed_form.rs"]
#[allow(dead_code)]
mod closed_form;
#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/mod.rs"]
mod corpus_checks;

use corpus_checks::root;
use fabric_engine::build::{scoped, term_lower as lower, BuildCx};
use fabric_engine::model_store::physical;
use fabric_engine::normalize::{expand, frame_placements, normalize, same};
use fabric_model::normalized::{Model, Table};
use fabric_model::optical::ConstraintMode;
use fabric_model::FabricDef;
use fabric_verilog::constraints::{ConstraintProperty, ConstraintSet, ConstraintValue, Evaluated};
use fabric_verilog::{
    elaborate::{BlockDesign, ElaboratedDesign, Elaborator},
    project::Project,
    specification::SpecificationRegistry,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::Duration,
};

struct OrientedBuild {
    flat: FabricDef,
    model: Model,
    blocks: BlockDesign,
    registry: SpecificationRegistry,
    constraints: ConstraintSet,
    scoped: Evaluated,
}

impl OrientedBuild {
    fn cx(&self) -> BuildCx<'_> {
        BuildCx::for_compilation(&self.blocks, &self.registry)
            .unwrap()
            .with_scoped(&self.scoped)
    }
}

const EDGE_MM: f64 = 81_300.0;

fn elaborator(project: &Project) -> Elaborator {
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    let authored = &project.manifest.resource_budgets;
    if let Some(seconds) = authored.elaboration_seconds {
        elaborator.limits.timeout = elaborator.limits.timeout.max(Duration::from_secs(seconds));
    }
    elaborator.omit_index_copies = true;
    elaborator
}

fn build(design: &Path) -> Result<OrientedBuild, String> {
    let archive = tempfile::tempdir().map_err(|e| e.to_string())?;
    physical::build_archive(design, archive.path(), ConstraintMode::Strict, false)
        .map_err(|e| format!("build_archive: {e:#}"))?;
    let (_, db) = physical::open_archive(archive.path()).map_err(|e| format!("{e:#}"))?;
    let stored = physical::load_primary(&db).map_err(|e| format!("{e:#}"))?;
    let flat = stored.fabric().map_err(|e| format!("{e:#}"))?;
    let project = Project::load(design).map_err(|e| format!("load: {e:#}"))?;
    let (registry, _) = fabric_engine::verilog::read_specifications(&project)
        .map_err(|e| format!("specifications: {e:#}"))?;
    let mut blocks = elaborator(&project)
        .elaborate_blocks(&project, &BTreeMap::new())
        .map_err(|e| format!("elaborate_blocks: {e:#}"))?;
    blocks
        .order_term_cells()
        .map_err(|e| format!("order_term_cells: {e:#}"))?;
    let scoped = scoped::evaluate(&project, &blocks).map_err(|e| format!("scoped: {e:#}"))?;
    let expanded = ElaboratedDesign {
        top: blocks.top.clone(),
        modules: blocks.modules.clone(),
        declarations: blocks.declarations.clone(),
        instances: blocks
            .tree
            .expand(10_000_000)
            .map_err(|e| format!("{e:#}"))?,
        evidence: blocks.evidence.clone(),
        terms: None,
    };
    let constraints =
        fabric_engine::verilog_constraints::prepare(&project, &expanded, &BTreeMap::new())
            .map_err(|e| format!("constraints: {e:#}"))?;
    let (model, _) =
        normalize(&flat, &blocks.tree, &constraints).map_err(|e| format!("normalize: {e:#}"))?;
    Ok(OrientedBuild {
        flat,
        model,
        blocks,
        registry,
        constraints,
        scoped,
    })
}

fn design_dir() -> std::path::PathBuf {
    root().join("examples/designs/oriented-frames")
}

/// A copy of the design in a temporary directory, with `edit` applied to its constraint script.
fn staged(edit: impl FnOnce(String) -> String) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for entry in fs::read_dir(design_dir()).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            fs::copy(entry.path(), dir.path().join(entry.file_name())).unwrap();
        }
    }
    let path = dir.path().join("constraints.tcl");
    let script = edit(fs::read_to_string(&path).unwrap());
    fs::write(path, script).unwrap();
    dir
}

// ---------------------------------------------------------------------------------------------
// The closed forms

fn phi() -> f64 {
    (1.0 + 5f64.sqrt()) / 2.0
}

/// A component `[a, b]` is `a + b phi`.
type Component = [i64; 2];
type Vector = [Component; 3];

fn value(c: Component) -> f64 {
    c[0] as f64 + c[1] as f64 * phi()
}

fn real(v: &Vector) -> [f64; 3] {
    v.map(value)
}

fn length(v: [f64; 3]) -> f64 {
    v.iter().map(|c| c * c).sum::<f64>().sqrt()
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let l = length(v);
    v.map(|c| c / l)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Pentagon,
    Hexagon,
}

/// The 32 faces as the statement gives them: (kind, normal, x axis).
fn faces() -> Vec<(Kind, Vector, Vector)> {
    let (zero, one, p, pm1) = ([0, 0], [1, 0], [0, 1], [-1, 1]);
    let sign =
        |v: Vector, s: [i64; 3]| -> Vector { [0, 1, 2].map(|i| [s[i] * v[i][0], s[i] * v[i][1]]) };
    // (a, b, c) -> (c, a, b), `k` times.
    let cyclic = |v: Vector, k: usize| -> Vector {
        let mut v = v;
        for _ in 0..k {
            v = [v[2], v[0], v[1]];
        }
        v
    };
    let mut out = Vec::new();
    for (kind, normal, x) in [
        (Kind::Pentagon, [zero, one, p], [one, zero, zero]),
        (Kind::Hexagon, [zero, p, pm1], [one, zero, zero]),
    ] {
        for k in 0..3 {
            for s1 in [1, -1] {
                for s2 in [1, -1] {
                    let s = [1, s1, s2];
                    out.push((kind, cyclic(sign(normal, s), k), cyclic(sign(x, s), k)));
                }
            }
        }
    }
    for s0 in [1, -1] {
        for s1 in [1, -1] {
            for s2 in [1, -1] {
                let s = [s0, s1, s2];
                out.push((
                    Kind::Hexagon,
                    sign([one, one, one], s),
                    sign([one, [-1, 0], zero], s),
                ));
            }
        }
    }
    out
}

fn plane_distance(kind: Kind) -> f64 {
    match kind {
        Kind::Hexagon => EDGE_MM * (3.0 * 3f64.sqrt() + 15f64.sqrt()) / 4.0,
        Kind::Pentagon => EDGE_MM * ((125.0 + 41.0 * 5f64.sqrt()) / 10.0).sqrt() / 2.0,
    }
}

fn kind_of(normal: &Vector) -> Kind {
    // |n|^2 = 1 + phi^2 = 3.618 for a pentagon normal, 3 for a hexagon normal.
    let squared: f64 = real(normal).iter().map(|c| c * c).sum();
    if (squared - 3.0).abs() < 1e-9 {
        Kind::Hexagon
    } else {
        assert!((squared - (1.0 + phi() * phi())).abs() < 1e-9, "{normal:?}");
        Kind::Pentagon
    }
}

/// The columns of the rotation: the images of `x`, `y` and `z = x cross y`.
fn columns(x: &Vector, y: &Vector) -> [[f64; 3]; 3] {
    let (x, y) = (unit(real(x)), unit(real(y)));
    [x, y, cross(x, y)]
}

fn apply(columns: &[[f64; 3]; 3], local: [f64; 3]) -> [f64; 3] {
    let mut out = [0.0; 3];
    for (axis, slot) in out.iter_mut().enumerate() {
        *slot = (0..3).map(|c| columns[c][axis] * local[c]).sum();
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The authored axes

/// What the script authored for each face pod: (target, normal, x axis, position).
fn authored(built: &OrientedBuild) -> Vec<(String, Vector, Vector, [i64; 3])> {
    let mut axes = std::collections::BTreeMap::new();
    let mut positions = std::collections::BTreeMap::new();
    for clause in &built.constraints.obligations {
        match (&clause.property, &clause.value) {
            (
                ConstraintProperty::OrientationAxes,
                ConstraintValue::OrientationAxes { x_axis, y_axis },
            ) => {
                axes.insert(clause.target.clone(), (*x_axis, *y_axis));
            }
            (ConstraintProperty::PositionMm, ConstraintValue::PositionMm { coordinates })
                if clause.target.ends_with("/pod") =>
            {
                positions.insert(clause.target.clone(), *coordinates);
            }
            _ => {}
        }
    }
    axes.into_iter()
        .map(|(target, (x, y))| {
            let position = positions[&target];
            (target, y, x, position)
        })
        .collect()
}

fn pod_dimensions() -> [(&'static str, [f64; 3]); 2] {
    [
        ("node", [1200.0, 300.0, -700.0]),
        ("leaf", [-1200.0, 900.0, 700.0]),
    ]
}

#[test]
fn each_hexagon_faces_three_equally_near_pentagons() {
    // The pentagons truncate the vertices of an icosahedron. Each old triangular
    // face leaves a hexagon. Check incidence independently of the axis table.
    let built = build(&design_dir().join("design.v")).unwrap();
    let frames = authored(&built);
    let mut neighbors = BTreeMap::new();
    for (target, h, _, _) in &frames {
        if kind_of(h) != Kind::Hexagon {
            continue;
        }
        let mut adjacent = 0;
        for (pod, p, _, _) in &frames {
            if kind_of(p) == Kind::Pentagon {
                let dot: f64 = real(h).iter().zip(real(p)).map(|(a, b)| a * b).sum();
                // In these unnormalized coordinates a cube diagonal dotted with
                // each of its three incident pentagons gives 1 + phi.
                assert!(
                    dot <= 1.0 + phi() + 1e-12,
                    "{target} too close to {pod}: {dot}"
                );
                if (dot - 1.0 - phi()).abs() < 1e-12 {
                    adjacent += 1;
                    *neighbors.entry(pod).or_insert(0) += 1;
                }
            }
        }
        assert_eq!(adjacent, 3, "{target}");
    }
    assert_eq!(neighbors.len(), 12);
    assert!(neighbors.values().all(|&n| n == 5));
}

#[test]
fn the_32_face_frames_equal_the_closed_forms() {
    let built = build(&design_dir().join("design.v")).unwrap();
    let authored = authored(&built);
    assert_eq!(authored.len(), 32);
    // The set of faces: exactly the statement's 12 pentagons and 20 hexagons, each with the
    // stated x axis, compared as exact integer pairs (a, b).
    let expected: BTreeSet<(Vector, Vector)> =
        faces().into_iter().map(|(_, n, x)| (n, x)).collect();
    assert_eq!(expected.len(), 32);
    let got: BTreeSet<(Vector, Vector)> = authored.iter().map(|(_, n, x, _)| (*n, *x)).collect();
    assert_eq!(got, expected, "the authored frames are the 32 faces");
    let pentagons = authored
        .iter()
        .filter(|(_, n, _, _)| kind_of(n) == Kind::Pentagon)
        .count();
    assert_eq!((pentagons, authored.len() - pentagons), (12, 20));

    let placed = frame_placements(&built.model).unwrap();
    for (target, normal, x, position) in &authored {
        // The authored centre is the closed form rounded once: within half a millimeter.
        let kind = kind_of(normal);
        let centre = unit(real(normal)).map(|c| c * plane_distance(kind));
        for axis in 0..3 {
            assert!(
                (position[axis] as f64 - centre[axis]).abs() <= 0.5 + 1e-6,
                "{target}: {position:?} against {centre:?}"
            );
        }
        // The pod and its devices, as the engine composes them.
        let rotation = columns(x, normal);
        let pod = &placed[target];
        assert_eq!(pod.position_mm, *position, "{target}");
        let entries = pod
            .orientation
            .expect("a pod on a face is turned in three dimensions");
        assert_eq!(pod.rotation_udeg, 0);
        for row in 0..3 {
            for column in 0..3 {
                let engine = entries[row * 3 + column] as f64 / (1u128 << 60) as f64;
                assert!(
                    (engine - rotation[column][row]).abs() < 1e-12,
                    "{target}: [{row}][{column}] {engine} against {}",
                    rotation[column][row]
                );
            }
        }
        // Each device sits at centre + R (offset): the authored position was rounded once (at
        // most 0.5 mm) and the composition rounds once more (at most 0.5 mm), so the engine is
        // within 1 mm of the closed form of the unrounded centre.
        for (device, offset) in pod_dimensions() {
            let exact = apply(&rotation, offset);
            let want = [0, 1, 2].map(|a| centre[a] + exact[a]);
            let got = placed[&format!("{target}/{device}")].position_mm;
            for axis in 0..3 {
                assert!(
                    (got[axis] as f64 - want[axis]).abs() <= 1.0 + 1e-6,
                    "{target}/{device}: {got:?} against {want:?}"
                );
            }
        }
    }
    // The flat model: a pod rack holds its position and the nine entries of its orientation.
    for (target, _, _, position) in &authored {
        let rack = built.flat.racks.iter().find(|r| r.id == *target).unwrap();
        let p = rack.position_3d.unwrap();
        assert_eq!(
            [p.x * 1000.0, p.y * 1000.0, p.z * 1000.0].map(|v| v.round() as i64),
            *position
        );
        assert_eq!(rack.rotation_udeg, None);
        let orientation = rack.orientation.as_ref().expect("an orientation");
        let entries = placed[target].orientation.unwrap();
        assert_eq!(
            orientation.to_vec(),
            entries.iter().map(|e| e.to_string()).collect::<Vec<_>>()
        );
    }
}

#[test]
fn the_pod_is_one_term_with_thirty_two_frame_rows_at_the_shell() {
    let built = build(&design_dir().join("design.v")).unwrap();
    let n = &built.model;
    let terms_of = |label: &str| {
        n.terms
            .iter()
            .filter(|(_, term)| term.label == label)
            .map(|(key, _)| *key)
            .collect::<Vec<_>>()
    };
    let pod = terms_of("od_pod");
    assert_eq!(pod.len(), 1, "the pod is one term, with no variant");
    assert!(n.terms[&pod[0]].variant_of.is_none());
    assert_eq!(n.placements.iter().filter(|p| p.term == pod[0]).count(), 32);
    let frames = |term| {
        n.rows
            .iter()
            .filter(|(row, _)| row.term == term && row.table == Table::PlacementFrames)
            .map(|(row, value)| (row.key.clone(), value.clone()))
            .collect::<Vec<_>>()
    };
    let shell = frames(terms_of("od_shell")[0]);
    assert_eq!(shell.len(), 32);
    for (key, row) in &shell {
        assert!(key.ends_with("/pod"), "{key}");
        assert!(row.get("rotation_udeg").is_none(), "{row}");
        let axes = row.get("axes").unwrap_or_else(|| panic!("{key}: {row}"));
        assert!(
            axes["x"].as_array().unwrap().len() == 3 && axes["y"].as_array().unwrap().len() == 3
        );
    }
    // One frame row as stored, for reference: pentagon face 0, (0, 1, phi) with x = (1, 0, 0).
    let rel = fabric_model::normalized::REL;
    let (key, row) = shell
        .iter()
        .find(|(key, _)| *key == format!("{rel}/faces[0]/pod"))
        .unwrap();
    assert_eq!(*key, format!("{rel}/faces[0]/pod"));
    assert_eq!(
        *row,
        json!({"offset_mm": [0, 99479, 160961], "axes": {"x": [1, 0, 0], "y": [0, 1, [0, 1]]}})
    );
    // The two devices of the pod: positions in the pod's own frame, no turn.
    let inner = frames(pod[0]);
    assert_eq!(inner.len(), 2);
    assert!(inner.iter().all(|(_, row)| row.get("axes").is_none()));
    // No rack row holds a position, a turn or an orientation: the frames derive them.
    assert!(n
        .rows
        .iter()
        .filter(|(row, _)| row.table == Table::Racks)
        .all(|(_, rack)| rack.get("orientation").is_none()
            && rack.get("rotation_udeg").is_none()
            && rack["position_3d"].is_null()));
    // expand_rows(lower(cx)) == expand(n) on all table rows.
    same(
        &fabric_engine::build::expand::expand_rows(&lower(&built.cx()).unwrap()).unwrap(),
        &expand(n).unwrap(),
    )
    .unwrap();
}

#[test]
fn detached_orientation_clauses_keep_the_authored_axes_and_origins() {
    use fabric_engine::{model_store, term_graph};
    use fabric_verilog::constraints::ConstraintObligation;

    let source = staged(|script| script);
    let design = source.path().join("design.v");
    let reference = build(&design).unwrap();
    let axes = ConstraintProperty::OrientationAxes;
    let expected: Vec<_> = reference
        .constraints
        .obligations
        .iter()
        .filter(|clause| clause.property == axes)
        .cloned()
        .collect();
    assert_eq!(expected.len(), 32);

    let archive = tempfile::tempdir().unwrap();
    let built = model_store::physical::build_archive(
        &design,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    assert_eq!(
        model_store::physical::rebuild_matching(
            &design,
            replay_dir.path(),
            ConstraintMode::Strict,
            &built.seal,
        )
        .unwrap(),
        built.seal
    );
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let stored = model_store::physical::load_primary(&db).unwrap();
    let shell = stored.model.cells_of(stored.model.root)[0].child;
    assert_eq!(
        stored.model.family_path_at(shell, 0).unwrap().as_deref(),
        Some("shell")
    );
    assert_eq!(
        stored
            .model
            .rows
            .iter()
            .filter(|(row, value)| row.term == shell
                && row.table == Table::PlacementFrames
                && value.get("axes").is_some())
            .count(),
        32
    );
    let mut stmt = db
        .prepare(
            "SELECT owner, target, value, location FROM authored_clause WHERE rule='RT_ORIENTATION_AXES' ORDER BY rowid",
        )
        .unwrap();
    let mut actual: Vec<(String, ConstraintValue, String)> = stmt
        .query_map([], |row| {
            let owner: String = row.get(0)?;
            let target: String = row.get(1)?;
            let raw_val: String = row.get(2)?;
            let location: String = row.get(3)?;
            assert_eq!(owner, "od_shell");
            let val: ConstraintValue = serde_json::from_str(&raw_val).unwrap();
            Ok((format!("shell/{target}"), val, location))
        })
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    actual.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        actual.len(),
        32,
        "detached inspect includes every authored orientation"
    );
    let expected_tuples: Vec<(String, ConstraintValue, String)> = expected
        .into_iter()
        .map(|c| (c.target, c.value, c.origins[0].to_string()))
        .collect();
    assert_eq!(actual, expected_tuples);
}

fn lowered_with(built: &OrientedBuild, threads: usize) -> Model {
    lower(&built.cx().with_threads(threads)).unwrap()
}

#[test]
fn one_and_eight_workers_agree() {
    let built = build(&design_dir().join("design.v")).unwrap();
    assert!(!built.scoped.scoped.is_empty());
    assert!(
        lowered_with(&built, 1) == lowered_with(&built, 8),
        "one and eight workers differ"
    );
}

// ---------------------------------------------------------------------------------------------
// Refusals

fn refused(dir: &tempfile::TempDir) -> String {
    let out = tempfile::tempdir().unwrap();
    match physical::build_archive(
        &dir.path().join("design.v"),
        out.path(),
        ConstraintMode::Strict,
        false,
    ) {
        Ok(_) => panic!("the design was accepted"),
        Err(error) => format!("{error:#}"),
    }
}

#[test]
fn a_non_orthogonal_pair_is_refused_naming_the_cell_and_both_vectors() {
    // Face 5's x axis replaced by a vector that is not orthogonal to its y axis.
    let dir = staged(|script| {
        let line = script
            .lines()
            .find(|l| l.contains("RT_ORIENTATION_AXES") && l.contains("{faces[5]/pod}"))
            .unwrap()
            .to_owned();
        let y = line
            .split(" y ")
            .nth(1)
            .unwrap()
            .split(" [get_cells")
            .next()
            .unwrap()
            .to_owned();
        script.replace(&line, &format!("    set_property RT_ORIENTATION_AXES {{x {{1 1 1}} y {y} [get_cells {{faces[5]/pod}}]"))
    });
    let message = refused(&dir);
    for needle in ["not orthogonal", "{1 1 1}", "{{0 -1} 0 1}"] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
}

#[test]
fn malformed_zero_and_doubled_orientations_are_refused() {
    let with = |extra: &str| {
        let extra = extra.to_owned();
        staged(move |script| format!("{script}\ncurrent_block od_pod {{\n{extra}\n}}\n"))
    };
    let message = refused(&with(
        "    set_property RT_ORIENTATION_AXES {x {1 {1 2 3} 0} y {0 1 0}} [get_cells node]",
    ));
    assert!(
        message.contains("neither an integer nor a pair"),
        "{message}"
    );
    let message = refused(&with(
        "    set_property RT_ORIENTATION_AXES {x {1.5 0 0} y {0 1 0}} [get_cells node]",
    ));
    assert!(message.contains("signed decimal integers"), "{message}");
    let message = refused(&with(
        "    set_property RT_ORIENTATION_AXES {x {1 0} y {0 1 0}} [get_cells node]",
    ));
    assert!(message.contains("exactly three components"), "{message}");
    let message = refused(&with(
        "    set_property RT_ORIENTATION_AXES {x {0 0 0} y {0 1 0}} [get_cells node]",
    ));
    assert!(message.contains("zero vector"), "{message}");
    let message = refused(&with(
        "    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 1 0}} [get_cells node]\n    set_property RT_ORIENTATION_AXES {x {0 1 0} y {1 0 0}} [get_cells node]",
    ));
    assert!(message.to_lowercase().contains("conflict"), "{message}");
    // A rotation and orientation axes on one cell: the conflict names both properties.
    let message = refused(&with(
        "    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 1 0}} [get_cells node]\n    set_property RT_ROTATION_DEG 90 [get_cells node]",
    ));
    for needle in [
        "conflicting RT_ROTATION_DEG",
        "RT_ORIENTATION_AXES",
        "node in block od_pod",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
}

#[test]
fn one_face_moved_changes_one_frame_row_and_nothing_else() {
    let model_of = |edit: fn(String) -> String| {
        let dir = staged(edit);
        build(&dir.path().join("design.v")).unwrap().model
    };
    let base = model_of(|s| s);
    let moved = model_of(|script| {
        let old = script
            .lines()
            .find(|l| l.contains("RT_POSITION_MM") && l.contains("{faces[7]/pod}"))
            .unwrap()
            .to_owned();
        let numbers: Vec<i64> = old
            .split('{')
            .nth(1)
            .unwrap()
            .split('}')
            .next()
            .unwrap()
            .split(' ')
            .map(|n| n.parse().unwrap())
            .collect();
        script.replace(
            &old,
            &format!(
                "    set_property RT_POSITION_MM {{{} {} {}}} [get_cells {{faces[7]/pod}}]",
                numbers[0] + 1,
                numbers[1],
                numbers[2]
            ),
        )
    });
    let differing: Vec<_> = base
        .rows
        .iter()
        .filter(|(key, value)| moved.rows.get(*key) != Some(*value))
        .map(|(key, _)| key.clone())
        .collect();
    assert_eq!(differing.len(), 1, "{differing:?}");
    assert_eq!(differing[0].table, Table::PlacementFrames);
    assert_eq!(
        differing[0].key,
        format!("{}/faces[7]/pod", fabric_model::normalized::REL)
    );
    assert_eq!(base.rows.len(), moved.rows.len());
    assert_eq!(base.terms, moved.terms);
    assert_eq!(base.placements, moved.placements);
    assert_eq!(base.context_overrides, moved.context_overrides);
}

// ---- Refusals above geometry that assumes a vertical axis (RT-ARCH-820 stage b) ----

const AXES: &str = "{x {1 0 0} y {0 0 1}}";

/// The panel-racks fixture with a facing on its row, an envelope and U frame on its racks, as
/// `verilog_rotation.rs` stages it.
fn facing_fixture(script: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = root().join("tests/fixtures/verilog/panel-racks");
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), dir.path().join(entry.file_name())).unwrap();
    }
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for c in specs["components"].as_array_mut().unwrap() {
        match c["id"].as_str().unwrap() {
            "pr.src_rack.v1" | "pr.dst_rack.v1" => {
                for (fact, mm) in [("width", 600), ("depth", 1000), ("height", 2000)] {
                    c["facts"][fact] = json!({"value":{"literal":mm},"unit":"millimeters"});
                }
                c["rack_geometry"] = json!({"u_pitch_mm": "44.45", "u_origin_mm": "100"});
            }
            "pr.row.v1" => c["rack_facing"] = json!("+z"),
            _ => {}
        }
    }
    fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        format!(
            "set row DC/HALL/ROW_0\n\
             set_property RT_ROW [get_cells $row] [get_cells $row/SRC_RACK]\n\
             set_property RT_ROW [get_cells $row] [get_cells $row/DST_RACK]\n\
             set_property RT_RACK_U 1 [get_cells $row/SRC_RACK/sw]\n\
             set_property RT_RACK_U 3 [get_cells $row/SRC_RACK/pp1]\n\
             set_property RT_RACK_U 1 [get_cells $row/DST_RACK/node0]\n\
             set_property RT_RACK_U 3 [get_cells $row/DST_RACK/node1]\n\
             set_property RT_RACK_U 5 [get_cells $row/DST_RACK/pp1]\n{script}"
        ),
    )
    .unwrap();
    dir
}

#[test]
fn a_rack_with_a_facing_under_a_general_frame_is_refused() {
    // Control: the same script with a yaw is accepted.
    let ok = facing_fixture(
        "set_property RT_POSITION_MM {10000 0 0} [get_cells $row/DST_RACK]\n\
         set_property RT_ROTATION_DEG 90 [get_cells $row/DST_RACK]\n",
    );
    let ok_out = tempfile::tempdir().unwrap();
    physical::build_archive(
        &ok.path().join("design.v"),
        ok_out.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let dir = facing_fixture(&format!(
        "set_property RT_POSITION_MM {{10000 0 0}} [get_cells $row/DST_RACK]\n\
         set_property RT_ORIENTATION_AXES {AXES} [get_cells $row/DST_RACK]\n"
    ));
    let message = refused(&dir);
    for needle in [
        "rack DC/HALL/ROW_0/DST_RACK faces +z",
        "turns in three dimensions",
        "RT_ORIENTATION_AXES",
        "RT-ARCH-820 stage b",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
    // A frame above the rack, written for the row, is the frame the message names.
    let dir = facing_fixture(&format!(
        "set_property RT_ORIENTATION_AXES {AXES} [get_cells $row]\n\
         current_block pr_row {{ set_property RT_POSITION_MM {{1000 0 0}} [get_cells DST_RACK] }}\n"
    ));
    let message = refused(&dir);
    for needle in ["frame DC/HALL/ROW_0)", "RT-ARCH-820 stage b"] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
}

const POSITIONS: &str = "set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/left/uplink]\nset_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/right/uplink]\n";
const ASSIGNMENT: &str = "set_property RT_ROUTE_POLICY fixed [get_cells site/cable]\nset_property RT_ROUTE_SEGMENTS {first second} [get_cells site/cable]\n";

/// The `direct` fixture wrapped in a datacenter site with a tray, as `verilog_physical_routes.rs`.
fn site(script: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = root().join("tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let path = dir.path().join("design.v");
    let design = fs::read_to_string(&path).unwrap().replace(
        "module design;",
        "(* rt_spec = \"example.site.v1\" *) module site;",
    );
    fs::write(
        path,
        format!("{design}\nmodule design; site site(); endmodule\n"),
    )
    .unwrap();
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    specs["components"][1]["facts"]["length"]["value"]["literal"] = json!(6000);
    specs["components"].as_array_mut().unwrap().push(json!({
        "id":"example.site.v1","revision":"1","kind":"datacenter",
        "source":{"title":"Explicit configured geometry","reference":"fixture","revision":"1"},
        "physical_context":{
            "facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]},
            "pathways":[{"id":"tray","name":"Tray","room":"room","segments":[
                {"id":"first","from":"left","to":"corner","polyline":[[1,2,1],[3,2,1]]},
                {"id":"second","from":"corner","to":"right","polyline":[[3,2,1],[5,2,1]]}]}],
            "route_policies":[{"id":"fixed","objective":"manual"}]
        }
    }));
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let path = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    dir
}

#[test]
fn a_connector_position_and_a_fixed_route_under_a_general_frame_are_refused() {
    // Controls: a quarter yaw above both is accepted (the positions are absolute and stay put).
    let ok_site = site(&format!(
        "{POSITIONS}{ASSIGNMENT}set_property RT_ROTATION_DEG 90 [get_cells site/left]\n"
    ));
    let ok_site_out = tempfile::tempdir().unwrap();
    physical::build_archive(
        &ok_site.path().join("design.v"),
        ok_site_out.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let message = refused(&site(&format!(
        "{POSITIONS}{ASSIGNMENT}set_property RT_ORIENTATION_AXES {AXES} [get_cells site/left]\n"
    )));
    for needle in [
        "frame site/left (RT_ORIENTATION_AXES x {1 0 0} y {0 0 1})",
        "turns the authored connector position of pin site/left/uplink",
        "RT-ARCH-820 stage b",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
    let message = refused(&site(&format!(
        "{POSITIONS}{ASSIGNMENT}set_property RT_ORIENTATION_AXES {AXES} [get_cells site/cable]\n"
    )));
    for needle in [
        "frame site/cable (RT_ORIENTATION_AXES x {1 0 0} y {0 0 1})",
        "turns the fixed route of cell site/cable",
        "RT-ARCH-820 stage b",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
}

#[test]
fn a_placed_rack_with_an_envelope_under_a_general_frame_is_refused_by_reach() {
    // The reach regions of racks are boxes over the floor: a rack with an envelope that a general
    // frame turned has none. Constructed on the flat model of the panel racks without a facing.
    let dir = facing_fixture(&format!(
        "set_property RT_POSITION_MM {{10000 0 0}} [get_cells $row/DST_RACK]\n\
         set_property RT_ORIENTATION_AXES {AXES} [get_cells $row/DST_RACK]\n"
    ));
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for c in specs["components"].as_array_mut().unwrap() {
        if c["id"] == "pr.row.v1" {
            c.as_object_mut().unwrap().remove("rack_facing");
        }
    }
    fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
    // The flat build runs the reach index over the placed racks and refuses the rack.
    let message = refused(&dir);
    for needle in [
        "rack DC/HALL/ROW_0/DST_RACK has an envelope",
        "turns in three dimensions",
        "RT-ARCH-820 stage b",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
    // Without an envelope the same rack may sit in any orientation.
    let ok = facing_fixture(&format!(
        "set_property RT_POSITION_MM {{10000 0 0}} [get_cells $row/DST_RACK]\n\
         set_property RT_ORIENTATION_AXES {AXES} [get_cells $row/DST_RACK]\n"
    ));
    let path = ok.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for c in specs["components"].as_array_mut().unwrap() {
        match c["id"].as_str().unwrap() {
            "pr.row.v1" => {
                c.as_object_mut().unwrap().remove("rack_facing");
            }
            "pr.src_rack.v1" | "pr.dst_rack.v1" => {
                for fact in ["width", "depth", "height"] {
                    c["facts"].as_object_mut().unwrap().remove(fact);
                }
                c.as_object_mut().unwrap().remove("rack_geometry");
            }
            _ => {}
        }
    }
    fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let ok_out = tempfile::tempdir().unwrap();
    let built = physical::build_archive(
        &ok.path().join("design.v"),
        ok_out.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let (_, db) = physical::open_archive(ok_out.path()).unwrap();
    let fabric = physical::load_primary(&db).unwrap().fabric().unwrap();
    let rack = fabric
        .racks
        .iter()
        .find(|r| r.id.ends_with("DST_RACK"))
        .unwrap();
    assert!(rack.orientation.is_some() && rack.envelope_mm.is_none());
    let replay = tempfile::tempdir().unwrap();
    assert_eq!(
        physical::rebuild_matching(
            &ok.path().join("design.v"),
            replay.path(),
            ConstraintMode::Strict,
            &built.seal,
        )
        .unwrap(),
        built.seal
    );
}
