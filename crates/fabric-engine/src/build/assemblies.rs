//! Cable assemblies (harnesses) and binary cable position maps over the term model
//! (RT-ARCH-1013).
//!
//! The flat build lowers each harness cable to one assembly record and its legs
//! (`routes::expand_harness`) and then runs `fabric_model::cable_assembly::validate_cable_assemblies`
//! over every record. What a harness lowers to depends on the parts its lanes meet, which are
//! wired in the terms above it, so one row per type cannot give the verdict.
//!
//! The lanes come from the nets that close in each term ([`super::reach::closed_harness_lanes`],
//! once per closing type, nothing listed). A lane of a harness at the cells `h` below a closing
//! term, meeting a part at the cells `p` below it, holds in every placement of the closing term.
//! The **context** of a placement of a term is the set of lanes its enclosing terms give it,
//! relative to it: stepping into a cell, a lane whose harness chain starts with the cell keeps
//! it stripped; a part chain that starts with the same cell is stripped too, and any other part
//! chain is kept as "up one level, then the cells" (and one level further for each cell below).
//! Two placements with equal contexts lower their harnesses alike. The distinct contexts of a
//! term are kept once, with the least placement (by rendered path, as [`super::least`] does); the
//! work is the number of distinct (term, context) pairs times the cells of the term, not the
//! number of placements.
//!
//! A harness is judged at that least placement: the code that lowers every cable runs for this
//! one cable ([`super::routes::harness_unit`], so a fault of its ends has the flat words), and the
//! assembly it makes is validated with the flat function.
use super::constraints::Whole;
use super::reach::{HarnessLane, Runs};
use super::routes::{harness_unit, harness_units, HarnessUnit, ModelSource};
use super::wiring::render_chain;
use super::{BuildCx, LocalCell};
use anyhow::Result;
use fabric_model::normalized::{Model, Table, TermKey};
use fabric_model::FabricDef;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// A part, from the placement a context is of: `up` levels up, then the cells down.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Rel {
    up: u32,
    cells: Vec<LocalCell>,
}

impl Rel {
    /// The same part from the child at `cell`.
    fn below(&self, cell: LocalCell) -> Self {
        match (self.up, self.cells.split_first()) {
            (0, Some((first, rest))) if *first == cell => Self {
                up: 0,
                cells: rest.to_vec(),
            },
            (up, _) => Self {
                up: up + 1,
                cells: self.cells.clone(),
            },
        }
    }
}

/// One lane of a harness, relative to a placement.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Lane {
    cable: Vec<LocalCell>,
    pin: u32,
    outer: (Rel, TermKey, u32),
    leaf: (Rel, TermKey, u32),
}

type Context = BTreeSet<Lane>;

/// A placement of a term that has a context: its cells from the root and its rendered path.
#[derive(Clone)]
struct Witness {
    path: String,
    chain: Vec<LocalCell>,
}

fn lane_of(found: &HarnessLane) -> Lane {
    Lane {
        cable: found.cable.clone(),
        pin: found.pin,
        outer: (
            Rel {
                up: 0,
                cells: found.outer.0.clone(),
            },
            found.outer.1,
            found.outer.2,
        ),
        leaf: (
            Rel {
                up: 0,
                cells: found.leaf.0.clone(),
            },
            found.leaf.1,
            found.leaf.2,
        ),
    }
}

/// The assembly check of the design: `Ok` when every harness placement class passes, else the
/// error of the least path.
pub fn check(cx: &BuildCx<'_>, model: &Model) -> Result<()> {
    let mut skeleton = FabricDef::new(&cx.design().top);
    skeleton.authored_connectors = cx.registry().authored_connectors();
    let catalog = skeleton
        .checked_connector_catalog()
        .map_err(anyhow::Error::msg)?;
    let src = ModelSource::new(model, cx);
    visit_harnesses(cx, |_, chain| judge(&src, &catalog, chain))
}

/// Harness lowering precedes the required endpoint check. When the latter fails,
/// verify that a required common face has a peer at its actual placement.
pub(super) fn check_common_mates(cx: &BuildCx<'_>) -> Result<()> {
    use super::internal::LocalPin;
    use super::wiring::{is_end, net_ends, Pinned};

    visit_harnesses(cx, |cable, chain| {
        let root = cx.ids().root();
        for pin in &cable.ends[0].pins {
            let end = Pinned {
                chain: chain.to_vec(),
                pin: LocalPin(*pin),
            };
            if net_ends(cx, root, &end)?
                .into_iter()
                .flatten()
                .any(|peer| peer.leaf.chain != chain && is_end(peer.kind))
            {
                return Ok(());
            }
        }
        anyhow::bail!(
            "{}",
            crate::verilog_harness::missing_common_face(&render_chain(cx, root, chain))
        )
    })
}

fn visit_harnesses(
    cx: &BuildCx<'_>,
    mut check: impl FnMut(&super::routes::CableTypeRow, &[LocalCell]) -> Result<()>,
) -> Result<()> {
    let ids = cx.ids();
    let mut types = HashMap::new();
    for term in ids.keys() {
        if let Some(row) = cx.get::<super::routes::CableTypes>(term)?.as_ref() {
            if row.harness.is_some() {
                types.insert(term, Arc::clone(row));
            }
        }
    }
    if types.is_empty() {
        return Ok(());
    }
    for term in ids.keys() {
        cx.get::<super::reach::Reach>(term)?;
    }
    let runs = cx.get::<Runs>(Whole)?;
    let closed = super::reach::closed_harness_lanes(cx, &runs)?;
    let mut own: HashMap<TermKey, Vec<Lane>> = HashMap::new();
    for (term, lanes) in closed {
        own.insert(term, lanes.iter().map(lane_of).collect());
    }
    let mut contexts: Vec<HashMap<Context, Witness>> = vec![HashMap::new(); ids.len()];
    contexts[ids.root().0 as usize].insert(
        Context::new(),
        Witness {
            path: String::new(),
            chain: Vec::new(),
        },
    );
    let mut failures: Vec<(String, anyhow::Error)> = Vec::new();
    for level in ids.levels().iter().rev() {
        for &term in level {
            let here = std::mem::take(&mut contexts[term.0 as usize]);
            if here.is_empty() {
                continue;
            }
            let own_lanes = own.get(&term).map(Vec::as_slice).unwrap_or(&[]);
            let paths = ids.paths(term);
            let cells = ids.block(term).cells.len();
            for (inherited, witness) in here {
                let mut by_cell: HashMap<LocalCell, Context> = HashMap::new();
                for lane in inherited.iter().chain(own_lanes.iter()) {
                    let Some((first, rest)) = lane.cable.split_first() else {
                        continue;
                    };
                    by_cell.entry(*first).or_default().insert(Lane {
                        cable: rest.to_vec(),
                        pin: lane.pin,
                        outer: (lane.outer.0.below(*first), lane.outer.1, lane.outer.2),
                        leaf: (lane.leaf.0.below(*first), lane.leaf.1, lane.leaf.2),
                    });
                }
                for index in 0..cells {
                    let cell = LocalCell(index as u32);
                    let context = by_cell.remove(&cell).unwrap_or_default();
                    let child = ids.child(term, cell);
                    if let Some(cable) = types.get(&child) {
                        let mut chain = witness.chain.clone();
                        chain.push(cell);
                        if let Err(error) = check(cable, &chain) {
                            failures.push((render_chain(cx, ids.root(), &chain), error));
                        }
                    }
                    let path = super::least::join(&witness.path, &paths.render(cell));
                    let slot = &mut contexts[child.0 as usize];
                    match slot.get_mut(&context) {
                        Some(least) if least.path <= path => {}
                        Some(least) => {
                            least.path = path;
                            least.chain = [&witness.chain[..], &[cell]].concat();
                        }
                        None => {
                            slot.insert(
                                context,
                                Witness {
                                    path,
                                    chain: [&witness.chain[..], &[cell]].concat(),
                                },
                            );
                        }
                    }
                }
            }
        }
    }
    match failures.into_iter().min_by(|a, b| a.0.cmp(&b.0)) {
        Some((_, error)) => Err(error),
        None => Ok(()),
    }
}

/// Check each saved harness in its actual wiring. A repeated closed owner
/// with one wiring context supplies one witness per local assembly when
/// its panel inventory cannot depend on an enclosing placement.
pub fn prove_saved_cable_assemblies(model: &Model) -> Result<Option<usize>> {
    let harness_types: BTreeSet<_> = model
        .rows
        .iter()
        .filter(|(key, row)| key.table == Table::CableTypes && !row["harness"].is_null())
        .map(|(key, _)| key.term)
        .collect();
    if harness_types.is_empty() {
        return Ok(Some(0));
    }
    if !model.variant_contexts.is_empty()
        || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
    {
        return Ok(None);
    }

    use super::wiring::WireSource;
    use fabric_verilog::specification::ComponentKind;

    let mut panel_terms = HashMap::new();
    let source = ModelSource::new(model, model);
    let mut total = 0usize;
    let mut assemblies = Vec::new();
    for (parent, cells) in &model.cells {
        let mut selected = cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| harness_types.contains(&cell.child))
            .peekable();
        if selected.peek().is_none() {
            continue;
        }
        let Some(&copies) = model.placement_counts.get(parent) else {
            return Ok(None);
        };
        // Closed wiring stays local in every placement. Panel inventory can
        // still depend on an enclosing device or rack above a non-rack owner.
        if copies != 1
            && (copies == 0
                || !source.pins(*parent)?.stubs.is_empty()
                || (source.kind(*parent)? != Some(ComponentKind::Rack)
                    && contains_panel(model, &source, *parent, &mut panel_terms)?)
                || model.contexts.terms[parent.0 as usize].len() != 1)
        {
            return Ok(None);
        }
        let prefix = model.contexts.placement(parent.0, 0, 0)?;
        for (index, _) in selected {
            total = total
                .checked_add(usize::try_from(copies)?)
                .ok_or_else(|| anyhow::anyhow!("physical assembly count overflow"))?;
            let mut path = prefix.clone();
            path.push(index.try_into()?);
            assemblies.push((
                model.chain_path(&path)?,
                path.into_iter().map(LocalCell).collect::<Vec<_>>(),
            ));
        }
    }
    if assemblies.is_empty() {
        return Ok(None);
    }
    assemblies.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));

    let mut skeleton = FabricDef::default();
    if let Some(authored) = model.root_facts.get("authored_connectors") {
        skeleton.authored_connectors = serde_json::from_value(authored.clone())?;
    }
    let catalog = skeleton
        .checked_connector_catalog()
        .map_err(anyhow::Error::msg)?;
    let unit = harness_units(&source, assemblies.iter().map(|(_, path)| path.as_slice()))?;
    anyhow::ensure!(
        unit.routes.cable_assemblies.len() == assemblies.len(),
        "the saved cable assembly inventory and its resolved routes disagree"
    );
    judge_unit(unit, &catalog)?;
    Ok(Some(total))
}

/// Check the placed harnesses together when their panel occupancy or lane membership
/// depends on placement. Only harnesses and the routes they actually touch enter the unit.
pub(crate) fn check_saved_assemblies(
    model: &Model,
    catalog: &fabric_model::connector_geometry::CheckedConnectorCatalog,
) -> Result<()> {
    if prove_saved_cable_assemblies(model)?.is_some() {
        return Ok(());
    }
    let mut chains = Vec::new();
    super::routes::for_each_cable_path(model, &mut |path, harness| {
        if harness {
            let chain = model
                .chain_of_path(path)
                .ok_or_else(|| anyhow::anyhow!("missing saved harness placement '{path}'"))?;
            chains.push(chain.into_iter().map(LocalCell).collect::<Vec<_>>());
        }
        Ok(())
    })?;
    let source = ModelSource::new(model, model);
    let unit = harness_units(&source, chains.iter().map(Vec::as_slice))?;
    anyhow::ensure!(
        unit.routes.cable_assemblies.len() == chains.len(),
        "the saved cable assembly inventory and its resolved routes disagree"
    );
    judge_unit(unit, catalog)
}

fn contains_panel(
    model: &Model,
    source: &ModelSource<'_>,
    term: TermKey,
    known: &mut HashMap<TermKey, bool>,
) -> Result<bool> {
    use super::wiring::WireSource;
    use fabric_verilog::specification::ComponentKind;

    if let Some(&contains) = known.get(&term) {
        return Ok(contains);
    }
    let mut contains = source.kind(term)? == Some(ComponentKind::Panel);
    for child in model.cells_of(term) {
        if contains {
            break;
        }
        contains = contains_panel(model, source, child.child, known)?;
    }
    known.insert(term, contains);
    Ok(contains)
}

/// One harness placement: its lowering by the flat code and the flat validation of its assembly.
fn judge(
    src: &ModelSource<'_>,
    catalog: &fabric_model::connector_geometry::CheckedConnectorCatalog,
    chain: &[LocalCell],
) -> Result<()> {
    judge_unit(harness_unit(src, chain)?, catalog)
}

fn judge_unit(
    unit: HarnessUnit,
    catalog: &fabric_model::connector_geometry::CheckedConnectorCatalog,
) -> Result<()> {
    let mut fabric = FabricDef::new("harness");
    fabric.cable_assemblies = unit.routes.cable_assemblies;
    fabric.connections = unit.routes.connections;
    fabric.connectors = unit.routes.connectors;
    fabric.panels = unit.panels;
    fabric_model::cable_assembly::validate_cable_assemblies(&fabric, catalog)
        .map_err(anyhow::Error::msg)
}

/// Resolve the first unlocated assembly against the detached model's actual route.
pub fn saved_unlocated_assembly_reason(model: &Model, path: &str) -> Result<Option<String>> {
    let Some(chain) = super::routes::PanelWires::new(model).chain_of(&[], path) else {
        return Ok(None);
    };
    unlocated_reason(&ModelSource::new(model, model), &chain).map(Some)
}

/// The flat reach diagnostic for one strand assembly when the design provides no locations.
pub(super) fn unlocated_reason(src: &ModelSource<'_>, chain: &[LocalCell]) -> Result<String> {
    use fabric_model::cable_reach::{AssemblyReach, CableReachIndex};

    let unit = harness_unit(src, chain)?;
    let assembly = unit
        .routes
        .cable_assemblies
        .first()
        .ok_or_else(|| anyhow::anyhow!("no assembly for the selected harness"))?;
    let empty = FabricDef::new("unlocated harness");
    let index = CableReachIndex::build(&empty)?;
    let AssemblyReach::Strands {
        unknown_terminals, ..
    } = index.assembly_reach(assembly)
    else {
        anyhow::bail!("cable assembly {} has no strands", assembly.id);
    };
    Ok(match unknown_terminals.first() {
        Some(terminal) => format!("terminal {terminal} could not be located"),
        None => "no mated strand pair is located".to_owned(),
    })
}
