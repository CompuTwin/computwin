//! The flat diagram rack order, composed over stored term scopes.
use fabric_engine::{
    placement_frame::{round_position_mm, Orientation},
    scoped_records::ScopedRecords,
};
use fabric_model::normalized::{Order, Table, TermKey, REL};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, PartialEq, Eq, Hash)]
struct PendingFrame {
    target: String,
    /// The target's world X relative to this scope's world X, in Q60 mm.
    x: i128,
    /// The target's world orientation, independent of its translation.
    orientation: Orientation,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct RackAt {
    target: String,
    /// Literal world X, if the rack is not targeted by an authored frame.
    x_bits: Option<u64>,
}

#[derive(PartialEq, Eq, Hash)]
struct Scope {
    base: TermKey,
    context: u32,
    orientation: Orientation,
    positioned: bool,
    pending: Vec<PendingFrame>,
    racks: Vec<RackAt>,
}

#[derive(Default)]
struct OwnGeometry {
    racks: Vec<RackAt>,
    max_world_x: Option<f64>,
}

impl OwnGeometry {
    fn include(&mut self, x: f64) {
        self.max_world_x = Some(self.max_world_x.map_or(x, |old| old.max(x)));
    }
}

struct RackTerm {
    unpositioned: Vec<String>,
    children: Vec<(String, usize)>,
    count: u128,
    literal_x: Option<f64>,
    /// The greatest X displacement of a framed rack below this scope.
    framed_x: Option<i128>,
}

pub(crate) struct RackDiagramOrder {
    root: usize,
    terms: Vec<RackTerm>,
    origin_x: f64,
}

impl RackDiagramOrder {
    pub(crate) fn build(scoped: &ScopedRecords) -> Option<Self> {
        let model = scoped.model();
        let position_table = |table| {
            matches!(
                table,
                Table::Racks | Table::Switches | Table::Computes | Table::Panels
            )
        };
        let changes_position = |table, pointer: &str| {
            position_table(table) && (pointer.starts_with("/position_3d") || pointer == "/id")
        };
        if model
            .orders
            .get(&Table::Racks)
            .copied()
            .unwrap_or(Order::Sorted)
            != Order::Sorted
            || model
                .context_overrides
                .iter()
                .any(|over| changes_position(over.table, &over.pointer))
            || model.placement_overrides.iter().any(|over| {
                over.table == Table::PlacementFrames || changes_position(over.table, &over.pointer)
            })
        {
            return None;
        }
        let mut own = HashMap::<TermKey, OwnGeometry>::new();
        // Older normalized models can carry literal positions in device groups.
        if let Some(groups) = model
            .root_facts
            .get("groups")
            .and_then(serde_json::Value::as_array)
        {
            for group in groups {
                for field in ["switches", "computes"] {
                    for device in group[field].as_array().into_iter().flatten() {
                        if let Some(x) = device["position_3d"]["x"].as_f64() {
                            own.entry(model.root).or_default().include(x);
                        }
                    }
                }
            }
        }
        for (key, row) in &model.rows {
            if !position_table(key.table) {
                continue;
            }
            let position = row["position_3d"]["x"].as_f64();
            if key.table == Table::Racks {
                let id = row["id"].as_str()?;
                let local = if key.term == model.root {
                    id
                } else {
                    let relative = id.strip_prefix(REL)?;
                    relative.strip_prefix('/').unwrap_or(relative)
                };
                own.entry(key.term).or_default().racks.push(RackAt {
                    target: local.to_owned(),
                    x_bits: position.map(f64::to_bits),
                });
            } else if let Some(x) = position {
                own.entry(key.term).or_default().include(x);
            }
        }
        let mut terms = Vec::new();
        let root = Self::fold(
            scoped,
            Scope {
                base: model.root,
                context: 0,
                orientation: Orientation::Yaw(0),
                positioned: false,
                pending: Vec::new(),
                racks: Vec::new(),
            },
            &own,
            &mut terms,
            &mut HashMap::new(),
        )?;
        let mut max_x = terms[root].literal_x.unwrap_or(f64::NEG_INFINITY);
        if let Some(x) = terms[root].framed_x {
            max_x = max_x.max(round_position_mm(x).ok()? as f64 / 1000.0);
        }
        let origin_x = if max_x.is_finite() { max_x + 3.0 } else { 0.0 };
        Some(Self {
            root,
            terms,
            origin_x,
        })
    }

    fn fold(
        scoped: &ScopedRecords,
        key: Scope,
        own: &HashMap<TermKey, OwnGeometry>,
        terms: &mut Vec<RackTerm>,
        memo: &mut HashMap<Scope, usize>,
    ) -> Option<usize> {
        if let Some(index) = memo.get(&key) {
            return Some(*index);
        }
        let term = scoped.term_of_public(key.base, key.context);
        let local = own.get(&term);
        let mut rack_rows = BTreeMap::new();
        for rack in key
            .racks
            .iter()
            .chain(local.into_iter().flat_map(|row| &row.racks))
        {
            if rack_rows
                .insert(rack.target.as_str(), rack.x_bits)
                .is_some()
            {
                return None;
            }
        }
        let mut framed_x = None;
        if key.positioned && rack_rows.remove("").is_some() {
            framed_x = Some(0);
        }
        let mut literal_x = local.and_then(|row| row.max_world_x);
        let mut count = 0u128;
        let mut children = Vec::new();

        // A distant ancestor can author a frame across several child scopes.
        // Keep its world orientation and rebase only the translation. Equivalent
        // pending clauses then share a term even when the world origins differ.
        let mut pending: BTreeMap<&str, (i128, Orientation)> = key
            .pending
            .iter()
            .map(|frame| (frame.target.as_str(), (frame.x, frame.orientation)))
            .collect();
        let origin = key.orientation.at_origin();
        for (target, frame) in scoped.authored_term_frames(term, key.context).ok()? {
            let framed = origin.then(frame).ok()?;
            if pending
                .insert(target, (framed.x_q60(), framed.orientation()))
                .is_some()
            {
                return None;
            }
        }
        let contexts = scoped.child_contexts(key.base, key.context);
        let mut consumed = 0;
        for (cell, (base, context)) in scoped.model().cells_of(key.base).iter().zip(contexts) {
            let direct = pending.get(cell.name.as_str()).copied();
            consumed += usize::from(direct.is_some());
            let (dx, orientation) = direct.unwrap_or((0, key.orientation));
            let prefix = format!("{}/", cell.name);
            let mut inherited = Vec::new();
            for (&target, &(x, orientation)) in pending.range(prefix.as_str()..) {
                let Some(target) = target.strip_prefix(&prefix) else {
                    break;
                };
                inherited.push(PendingFrame {
                    target: target.to_string(),
                    x: x.checked_sub(dx)?,
                    orientation,
                });
            }
            consumed += inherited.len();
            let mut racks = Vec::new();
            if let Some(x_bits) = rack_rows.remove(cell.name.as_str()) {
                racks.push(RackAt {
                    target: String::new(),
                    x_bits,
                });
            }
            let below: Vec<_> = rack_rows
                .range(prefix.as_str()..)
                .take_while(|(target, _)| target.starts_with(&prefix))
                .map(|(&target, &x_bits)| (target, x_bits))
                .collect();
            for (target, x_bits) in below {
                rack_rows.remove(target);
                racks.push(RackAt {
                    target: target[prefix.len()..].to_owned(),
                    x_bits,
                });
            }
            let child_index = Self::fold(
                scoped,
                Scope {
                    base,
                    context,
                    orientation,
                    positioned: direct.is_some(),
                    pending: inherited,
                    racks,
                },
                own,
                terms,
                memo,
            )?;
            let child = &terms[child_index];
            count = count.checked_add(child.count)?;
            if child.count > 0 {
                children.push((cell.name.clone(), child_index));
            }
            if let Some(x) = child.literal_x {
                literal_x = Some(literal_x.map_or(x, |old| old.max(x)));
            }
            if let Some(x) = child.framed_x {
                framed_x = framed_x.max(Some(dx.checked_add(x)?));
            }
        }
        if consumed != pending.len() {
            return None;
        }
        let mut unpositioned = Vec::new();
        for (target, x_bits) in rack_rows {
            if let Some(x) = x_bits.map(f64::from_bits) {
                literal_x = Some(literal_x.map_or(x, |old| old.max(x)));
            } else {
                unpositioned.push(target.to_owned());
            }
        }
        count = count.checked_add(unpositioned.len() as u128)?;
        let index = terms.len();
        terms.push(RackTerm {
            unpositioned,
            children,
            count,
            literal_x,
            framed_x,
        });
        memo.insert(key, index);
        Some(index)
    }

    fn before(&self, index: usize, prefix: &str, target: &str) -> (u128, bool) {
        let term = &self.terms[index];
        if !target.starts_with(prefix) {
            return (if prefix < target { term.count } else { 0 }, false);
        }
        let path = |tail: &str| match (prefix.is_empty(), tail.is_empty()) {
            (true, _) => tail.to_owned(),
            (_, true) => prefix.to_owned(),
            _ => format!("{prefix}/{tail}"),
        };
        let mut before = 0;
        let mut found = false;
        for local in &term.unpositioned {
            let absolute = path(local);
            before += u128::from(absolute.as_str() < target);
            found |= absolute == target;
        }
        for (name, index) in &term.children {
            let (count, matches) = self.before(*index, &path(name), target);
            before += count;
            found |= matches;
        }
        (before, found)
    }

    pub(crate) fn position(&self, id: &str) -> Option<fabric_model::PositionDef> {
        let (rank, found) = self.before(self.root, "", id);
        found.then(|| fabric_viewer_core::layout::rack_diagram_position(self.origin_x, rank))
    }
}
