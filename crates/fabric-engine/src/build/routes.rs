//! Route tables as segments (RT-ARCH-814 step 4b.5b-1).
//!
//! The flat lowering writes its route tables (`connections`, `connectors`, `cable_assemblies`,
//! `end_faces`, `binary_cable_position_maps`, `internal_topology.fabric_links` and the
//! `fabric_terminals` of the topology instances) in one loop over the cable instances. `normalize`
//! cannot re-home them to the term that instantiates a cable, because the flat rows no longer name
//! the panel lanes in between nor the stub ends (they hold two device ends and cable ids only). So
//! the term track holds no flat route rows. It holds five tables, all keyed by block type, and the
//! flat tables are derived from them by [`expand_routes`]:
//!
//! - `CableTypes` (one row per cable type, key ""): connector, positions, lengths, lane map, binary
//!   map, and for a harness its assembly template and legs. The type-level cable checks run here,
//!   once per type, with the flat error words.
//! - `Cables` (one row per cable cell of a term, key the cell's local name): per end face and lane
//!   its end, a terminal of the term (cells below it and a pin), the port bits it leaves the term
//!   through, or neither (a dark harness leg).
//! - `PassiveMaps` (one row per panel type): the lane continuity between its front and back.
//! - `Faces` (one row per terminal of a part type, key the terminal id): its lane face, its
//!   connector and whether it is a fabric port.
//! - `Nets` (one row per term): the net bundles with their ends (the facts of `Pins`), the export
//!   aliases and the part kind.
//!
//! Rows hold cell indexes and pins, not path strings: a cable end is `(cells below the term, pin)`
//! and a path is rendered only when a flat row is derived. Resolution (`net_ends`, `canonical`,
//! `attached`) is the code of `wiring`, run over [`ModelSource`] instead of the `BuildCx` facts
//! (the trait `wiring::WireSource`): one algorithm, so the rows cannot drift from the facts.
//!
//! The flat order of each table is a construction order (cable instance paths in string order,
//! then composed passive paths by start), applied by [`expand_routes`]; no rank is stored.
use super::internal::{End, LocalNet, LocalNetEnds, LocalPin, NetEnd, PinsOf, Stub};
use super::parts::{bound_of, Bound, Row};
use super::wiring::{
    self, canonical, is_end, net_ends_from_stub, render_chain, render_terminal, terms_along,
    Attached, ExportMap, Held, PanelMap, Pinned, SegmentEnd, Segments, Structure, WireSource,
};
use super::{BuildCx, Fact, LocalCell};
use crate::verilog_harness::{harness, is_harness};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::{
    binary_cable_map::BinaryCablePositionMap,
    cable_assembly::{AssemblyLeg, AssemblyTermination, CableAssemblyDef},
    conductors::EndFace,
    internal_topology::InternalFabricLink,
    normalized::{absolutize, Model, RowKey, Table, TermKey, REL},
    CableMedium, ConnectionDef, ConnectorDef, Length, PartSpec, PolarityType,
};
use fabric_verilog::{
    identity::escape,
    specification::{self as spec, ComponentKind},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};

mod selected_parts;
mod witnessed_paths;
pub(crate) use selected_parts::RouteSelection;

// ---------------------------------------------------------------------------------------------
// Rows

/// One end face of a cable type: its name (the lane group id, or the terminal id of a plain cable
/// without lane groups) and its terminals in lane order, by index in the specification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndType {
    pub name: String,
    pub pins: Vec<u32>,
    /// The connector of this end: the `connector` of the cable's terminals for it (RT-ARCH-974).
    pub connector: String,
    /// Whether that connector mates its own spelling (`connectors_mate`'s equal-spelling rule,
    /// RT-ARCH-974), decided once per type from the design's catalog.
    pub mates_itself: bool,
}

/// One leg of a harness: a common lane and the branch lane it reaches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegType {
    pub from_terminal: String,
    pub from_pair: usize,
    pub to_terminal: String,
    pub to_pair: usize,
    pub crossed: bool,
}

impl LegType {
    /// Give the validated type-level leg its placed assembly identity.
    pub fn at(&self, path: &str) -> AssemblyLeg {
        AssemblyLeg {
            assembly: path.to_owned(),
            from_terminal: self.from_terminal.clone(),
            from_pair: self.from_pair,
            to_terminal: self.to_terminal.clone(),
            to_pair: self.to_pair,
            crossed: self.crossed,
        }
    }
}

/// One branch face of a harness (end `i + 1` of the type).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchType {
    pub id: String,
    /// A lane group (a whole face), not one ungrouped terminal.
    pub grouped: bool,
    /// Its connector carries exactly one active pair.
    pub single_pair: bool,
}

/// What a harness states beyond a plain cable.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarnessType {
    /// The unmated assembly of the specification; its id is the cable's path at expansion.
    pub template: CableAssemblyDef,
    pub legs: Vec<LegType>,
    pub length_nm: Length,
    pub medium: CableMedium,
    pub branches: Vec<BranchType>,
}

/// `CableTypes`: what a cable type states once, whatever its placements.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CableTypeRow {
    pub medium: CableMedium,
    pub positions: u16,
    pub lane_positions: u16,
    pub length_nm: Option<Length>,
    pub length_unknown: Option<String>,
    pub polarity: Option<PolarityType>,
    pub part: Option<PartSpec>,
    /// The terminal ids by pin.
    pub terminals: Vec<String>,
    pub ends: Vec<EndType>,
    /// Lane `l` of end 0 reaches lane `lane_map[l]` of end 1 (a plain cable).
    pub lane_map: Vec<usize>,
    /// The binary position map, its connector ids spelled relative to the cable (`REL` + `/` +
    /// lane group).
    pub binary_map: Option<BinaryCablePositionMap>,
    pub harness: Option<HarnessType>,
    /// The fabric service resources the type's specification annotates its cable with (4b.5d): the
    /// resources of the link of a route that is exactly one such cable.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub service_resources: Vec<String>,
}

impl CableTypeRow {
    /// Width of the connection represented by a verified cable transition.
    pub(crate) fn lane_strands(&self, first: u32, last: u32) -> Option<u16> {
        let Some(harness) = &self.harness else {
            return Some(self.lane_positions);
        };
        let branch = self
            .ends
            .get(1..)?
            .iter()
            .find(|end| end.pins.contains(&first) || end.pins.contains(&last))?;
        let terminal = harness
            .template
            .terminals
            .iter()
            .find(|t| t.id == branch.name)?;
        Some(if branch.pins.len() > 1 {
            fabric_model::connector_geometry::ACTIVE_PAIR_POSITIONS
        } else {
            terminal.positions
        })
    }

    /// The connector of the end that holds terminal `pin`: the `connector` of the cable's terminal
    /// for that end (RT-ARCH-974).
    pub fn end_connector_of(&self, pin: u32) -> Option<&str> {
        self.ends
            .iter()
            .find(|end| end.pins.contains(&pin))
            .map(|end| end.connector.as_str())
    }
}

/// One lane end of a cable cell as the term that instantiates the cable sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndRow {
    /// The terminal of the term the net meets: the cells below the term and the pin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<(Vec<u32>, u32)>,
    /// The port bits of the term the net leaves it through (port, bit).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exits: Vec<(String, u64)>,
}

/// `Cables`: one cable cell of a term.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CableRow {
    pub cell: u32,
    /// The module type of the cell (for a reader of the rows; the structure gives the term).
    pub cable_type: String,
    /// Per end face of the type, per lane.
    pub ends: Vec<Vec<EndRow>>,
}

/// `PassiveMaps`: the lane continuity of a panel type, by pin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassiveRow {
    pub front: Vec<u32>,
    pub back: Vec<u32>,
    /// Front lane `i` continues into back lane `mapping[i]`.
    pub mapping: Vec<u32>,
}

/// `Faces`: one terminal of a part type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaceRow {
    pub pin: u32,
    /// The whole face the terminal belongs to (`verilog_lanes::face_of`), its lane count and the
    /// terminal's lane in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lanes: Option<u32>,
    /// The terminal's own connector spelling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector: Option<String>,
    /// `verilog_internal::is_fabric_port` for this terminal.
    pub fabric_port: bool,
}

// ---------------------------------------------------------------------------------------------
// The facts that produce the rows

fn medium_of(medium: spec::CableMedium) -> CableMedium {
    match medium {
        spec::CableMedium::Fiber => CableMedium::Fiber,
        spec::CableMedium::Copper => CableMedium::Copper,
    }
}

/// `CableTypes`: the row of a cable type, with the type-level checks of the flat cable loop (the
/// connector declared on each end, the position count, the lane positions, the polarity against
/// the lane map, the length): once per type, in the flat words. `None` for a type that is no cable.
pub struct CableTypes;

impl Fact for CableTypes {
    type Key = TermKey;
    type Value = Option<Arc<CableTypeRow>>;
    const NAME: &'static str = "CableTypes";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let bound = cx.get::<Bound>(term)?;
        let Some(bound) = bound_of(&bound).filter(|b| b.specification.kind == ComponentKind::Cable)
        else {
            return Ok(None);
        };
        let catalog = cx.catalog()?;
        let least = super::least::least_prefix(cx, term);
        let name = least.as_deref().unwrap_or_else(|| cx.ids().name(term));
        Ok(Some(Self::from_bound(bound, &catalog, name)?))
    }
}

impl CableTypes {
    /// Reuse the source cable-type checks on exact bound rows in a sealed archive.
    pub(crate) fn from_bound(
        bound: &spec::BoundSpecification,
        catalog: &fabric_model::connector_geometry::CheckedConnectorCatalog,
        name: &str,
    ) -> Result<Arc<CableTypeRow>> {
        let specification = &bound.specification;
        let pin_of: HashMap<&str, u32> = specification
            .terminals
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id.as_str(), i as u32))
            .collect();
        let pins = |terminals: &mut dyn Iterator<Item = &str>| -> Result<Vec<u32>> {
            terminals
                .map(|id| pin_of.get(id).copied().context("validated lane terminal"))
                .collect()
        };
        let terminals: Vec<String> = specification
            .terminals
            .iter()
            .map(|t| t.id.clone())
            .collect();
        let cable = bound
            .cable
            .as_ref()
            .context("cable instance is missing cable facts")?;
        if is_harness(bound) {
            let shape = harness(catalog, name, bound)?;
            let end_connector = |pins: &[u32]| -> Result<String> {
                specification.terminals[pins[0] as usize]
                    .connector
                    .clone()
                    .with_context(|| format!("cable {name} end declares no connector"))
            };
            let common_pins = pins(&mut shape.common.terminals.iter().map(String::as_str))?;
            let mut ends = vec![EndType {
                name: shape.common.id.clone(),
                connector: end_connector(&common_pins)?,
                mates_itself: catalog.mates_itself(&end_connector(&common_pins)?),
                pins: common_pins,
            }];
            let mut branches = Vec::new();
            for (index, branch) in shape.branches.iter().enumerate() {
                let branch_pins = pins(&mut branch.lanes.iter().map(|t| t.id.as_str()))?;
                ends.push(EndType {
                    name: branch.id.to_owned(),
                    connector: end_connector(&branch_pins)?,
                    mates_itself: catalog.mates_itself(&end_connector(&branch_pins)?),
                    pins: branch_pins,
                });
                branches.push(BranchType {
                    id: branch.id.to_owned(),
                    grouped: branch.grouped,
                    single_pair: crate::verilog_harness::single_pair_branch(
                        catalog, name, &shape, index,
                    ),
                });
            }
            let mut template = shape.template.clone();
            template.id = String::new();
            return Ok(Arc::new(CableTypeRow {
                medium: shape.medium,
                positions: 0,
                lane_positions: 0,
                length_nm: Some(shape.length),
                length_unknown: None,
                polarity: None,
                part: crate::verilog::authored_device_part(specification),
                terminals,
                ends,
                lane_map: Vec::new(),
                binary_map: None,
                harness: Some(HarnessType {
                    template,
                    legs: shape
                        .legs
                        .iter()
                        .map(|leg| LegType {
                            from_terminal: leg.from_terminal.clone(),
                            from_pair: leg.from_pair,
                            to_terminal: leg.to_terminal.clone(),
                            to_pair: leg.to_pair,
                            crossed: leg.crossed,
                        })
                        .collect(),
                    length_nm: shape.length,
                    medium: shape.medium,
                    branches,
                }),
                service_resources: specification.fabric_service_resources.clone(),
            }));
        }
        let end_faces = crate::verilog_cable_rows::cable_ends(name, specification)?;
        let lanes = end_faces[0].1.len();
        let (profile, end_connectors) =
            crate::verilog_cable_rows::check_cable_head(catalog, name, cable, &end_faces)?;
        let (length, length_unknown) = crate::verilog_cable_rows::cable_length(name, bound)?;
        let (positions, lane_positions) = crate::verilog_cable_rows::cable_positions(
            name,
            catalog,
            cable,
            end_connectors[0],
            &profile,
            lanes,
        )?;
        // The map's connector ids are spelled relative to the cable: `REL/<lane group>`.
        let (binary_map, lane_map) = crate::verilog_cable_rows::lane_destinations_of(
            &REL.to_string(),
            specification,
            lanes,
        )?;
        let polarity = crate::verilog_cable_rows::check_polarity(
            name,
            specification,
            &profile,
            lanes,
            &lane_map,
        )?;
        let ends = end_faces
            .iter()
            .zip(&end_connectors)
            .map(|((face, terminals), connector)| {
                Ok(EndType {
                    name: (*face).to_owned(),
                    pins: pins(&mut terminals.iter().map(|t| t.id.as_str()))?,
                    connector: (*connector).to_owned(),
                    mates_itself: catalog.mates_itself(connector),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Arc::new(CableTypeRow {
            medium: medium_of(cable.medium),
            positions,
            lane_positions,
            length_nm: length,
            length_unknown,
            polarity,
            part: crate::verilog::authored_device_part(specification),
            terminals,
            ends,
            lane_map,
            binary_map,
            harness: None,
            service_resources: specification.fabric_service_resources.clone(),
        }))
    }
}

/// `Faces`: the terminals of a part type, in specification order (nothing for a cable, whose
/// terminals are in `CableTypes`).
pub struct Faces;

impl Fact for Faces {
    type Key = TermKey;
    type Value = Vec<(String, FaceRow)>;
    const NAME: &'static str = "Faces";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let bound = cx.get::<Bound>(term)?;
        let Some(bound) = bound_of(&bound).filter(|b| b.specification.kind != ComponentKind::Cable)
        else {
            return Ok(Vec::new());
        };
        let specification = &bound.specification;
        let kind = specification.kind;
        let groups: HashMap<&str, &spec::LaneGroup> = specification
            .lane_groups
            .iter()
            .map(|g| (g.id.as_str(), g))
            .collect();
        let mut out = Vec::with_capacity(specification.terminals.len());
        for (pin, terminal) in specification.terminals.iter().enumerate() {
            // `verilog_lanes::face_of`, by an index of the groups: a panel's face is named by its
            // group, any other part's by its first lane.
            let face = terminal
                .lane_group
                .as_deref()
                .and_then(|group| groups.get(group))
                .and_then(|group| {
                    let id = if kind == ComponentKind::Panel {
                        group.id.as_str()
                    } else {
                        group.terminals.first()?.as_str()
                    };
                    let lane = group.terminals.iter().position(|t| t == &terminal.id)?;
                    Some((id.to_owned(), lane as u32, group.terminals.len() as u32))
                });
            let fabric_port = match kind {
                ComponentKind::Panel => true,
                ComponentKind::Computer | ComponentKind::Switch => terminal.logical_index.is_some(),
                _ => false,
            };
            out.push((
                terminal.id.clone(),
                FaceRow {
                    pin: pin as u32,
                    face: face.as_ref().map(|f| f.0.clone()),
                    lane: face.as_ref().map(|f| f.1),
                    lanes: face.as_ref().map(|f| f.2),
                    connector: terminal.connector.clone(),
                    fabric_port,
                },
            ));
        }
        Ok(out)
    }
}

/// The nets of a term as a row: the bundles' ends as flat integers `[offset, len, tag, cell, a, b]`
/// (tag 0, a part: `a` the first pin; tag 1, a stub: `a` the child class and `b` its offset), the
/// stubs, the export aliases and the part kind. The indexes of `PinsOf` are derived on decoding.
pub fn nets_row(kind: Option<ComponentKind>, pins: &PinsOf, exports: &ExportMap) -> Value {
    let nets: Vec<Vec<u64>> = pins
        .nets
        .iter()
        .map(|net| {
            let mut flat = Vec::with_capacity(net.ends.len() * 6);
            for e in &net.ends {
                flat.extend([e.offset, e.len]);
                match e.end {
                    End::Part { cell, pin } => {
                        flat.extend([0, u64::from(cell.0), u64::from(pin.0), 0])
                    }
                    End::Stub {
                        cell,
                        class,
                        offset,
                    } => flat.extend([1, u64::from(cell.0), u64::from(class.0), offset]),
                }
            }
            flat
        })
        .collect();
    let stubs: Vec<Value> = pins
        .stubs
        .iter()
        .map(|s| json!([s.port, s.offset, s.len, s.net.0, s.net_offset]))
        .collect();
    let exports: BTreeMap<String, Value> = exports
        .iter()
        .map(|(pin, (cells, target))| {
            (
                pin.to_string(),
                json!([cells.iter().map(|c| c.0).collect::<Vec<_>>(), target.0]),
            )
        })
        .collect();
    let mut row = json!({ "nets": nets, "stubs": stubs, "exports": exports });
    if let Some(kind) = kind {
        row["kind"] = serde_json::to_value(kind).expect("a kind serializes");
    }
    row
}

fn as_u64(value: &Value) -> Result<u64> {
    value.as_u64().context("a net row holds a number")
}

/// The inverse of [`nets_row`].
pub fn decode_nets(row: &Value) -> Result<(Option<ComponentKind>, PinsOf, ExportMap)> {
    let kind = row
        .get("kind")
        .map(|k| serde_json::from_value(k.clone()))
        .transpose()?;
    let mut pins = PinsOf::default();
    for net in row["nets"].as_array().context("a nets row holds nets")? {
        let flat = net.as_array().context("a net holds its ends")?;
        ensure!(flat.len() % 6 == 0, "a net holds ends of six numbers");
        let mut ends = Vec::with_capacity(flat.len() / 6);
        for e in flat.chunks(6) {
            let (offset, len) = (as_u64(&e[0])?, as_u64(&e[1])?);
            let (cell, a, b) = (as_u64(&e[3])? as u32, as_u64(&e[4])?, as_u64(&e[5])?);
            let end = match as_u64(&e[2])? {
                0 => End::Part {
                    cell: LocalCell(cell),
                    pin: LocalPin(a as u32),
                },
                1 => End::Stub {
                    cell: LocalCell(cell),
                    class: LocalNet(a as u32),
                    offset: b,
                },
                tag => bail!("a net end has tag {tag}"),
            };
            ends.push(NetEnd { offset, len, end });
        }
        pins.nets.push(LocalNetEnds { ends });
    }
    for stub in row["stubs"].as_array().context("a nets row holds stubs")? {
        let s = stub.as_array().context("a stub holds five fields")?;
        ensure!(s.len() == 5, "a stub holds five fields");
        pins.stubs.push(Stub {
            port: s[0].as_str().context("a stub names its port")?.to_owned(),
            offset: as_u64(&s[1])?,
            len: as_u64(&s[2])?,
            net: LocalNet(as_u64(&s[3])? as u32),
            net_offset: as_u64(&s[4])?,
        });
    }
    pins.index();
    let mut exports = ExportMap::new();
    for (pin, value) in row["exports"]
        .as_object()
        .context("a nets row holds exports")?
    {
        let cells = value[0]
            .as_array()
            .context("an export holds its cells")?
            .iter()
            .map(|c| Ok(LocalCell(as_u64(c)? as u32)))
            .collect::<Result<Vec<_>>>()?;
        exports.insert(
            pin.parse().context("an export is keyed by its pin")?,
            (cells, LocalPin(as_u64(&value[1])? as u32)),
        );
    }
    Ok((kind, pins, exports))
}

fn end_row(end: &SegmentEnd) -> EndRow {
    EndRow {
        terminal: end
            .terminals
            .first()
            .map(|t| (t.chain.iter().map(|c| c.0).collect(), t.pin.0)),
        exits: end.exits.clone(),
    }
}

/// `RouteRows`: every row of the five tables one term owns, in table and key order.
pub struct RouteRows;

impl Fact for RouteRows {
    type Key = TermKey;
    type Value = Vec<Row>;
    const NAME: &'static str = "RouteRows";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let ids = cx.ids();
        let mut rows = Vec::new();
        let value = |v: &dyn erased::Ser| v.to_value();
        if let Some(row) = &*cx.get::<CableTypes>(term)? {
            rows.push(Row {
                table: Table::CableTypes,
                key: String::new(),
                value: value(&**row),
            });
        }
        for segment in &cx.get::<Segments>(term)?.cables {
            let row = CableRow {
                cell: segment.cell.0,
                cable_type: ids.name(segment.cable).to_owned(),
                ends: segment
                    .ends
                    .iter()
                    .map(|face| face.iter().map(end_row).collect())
                    .collect(),
            };
            rows.push(Row {
                table: Table::Cables,
                key: ids.paths(term).render(segment.cell),
                value: value(&row),
            });
        }
        if let Some(map) = &*cx.get::<PanelMap>(term)? {
            rows.push(Row {
                table: Table::PassiveMaps,
                key: String::new(),
                value: value(&PassiveRow {
                    front: map.front.iter().map(|p| p.0).collect(),
                    back: map.back.iter().map(|p| p.0).collect(),
                    mapping: map.mapping.clone(),
                }),
            });
        }
        for (id, face) in cx.get::<Faces>(term)?.iter() {
            rows.push(Row {
                table: Table::Faces,
                key: id.clone(),
                value: value(face),
            });
        }
        let kind = cx.kind(term)?;
        let pins = cx.pins(term)?;
        let exports = cx.exports(term)?;
        let has_nets = !pins.nets.is_empty() || !pins.stubs.is_empty();
        if kind.is_some() || has_nets || !exports.is_empty() {
            rows.push(Row {
                table: Table::Nets,
                key: String::new(),
                value: nets_row(kind, &pins, &exports),
            });
        }
        rows.sort_by(|a, b| (a.table, &a.key).cmp(&(b.table, &b.key)));
        Ok(rows)
    }
}

mod erased {
    pub trait Ser {
        fn to_value(&self) -> serde_json::Value;
    }
    impl<T: serde::Serialize> Ser for T {
        fn to_value(&self) -> serde_json::Value {
            serde_json::to_value(self).expect("a row serializes")
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The model as a source of nets

/// Everything one term's rows hold, decoded.
struct TermData {
    kind: Option<ComponentKind>,
    pins: Arc<PinsOf>,
    exports: Arc<ExportMap>,
    terminal_ids: Vec<String>,
    terminal_pins: OnceLock<HashMap<String, LocalPin>>,
    faces: HashMap<String, FaceRow>,
    cable: Option<Arc<CableTypeRow>>,
    power: Option<Arc<fabric_model::conductors::PowerPart>>,
    passive: Option<PassiveRow>,
    /// The lane continuity of a cable type, and of a panel type, both ways, by pin.
    partner: Option<HashMap<u32, u32>>,
    across: Option<HashMap<u32, u32>>,
}

/// Decoded wiring terms for one immutable model.
pub(crate) struct ModelWiringRows(Arc<[OnceLock<Arc<TermData>>]>);

impl ModelWiringRows {
    pub(crate) fn new(model: &Model) -> Self {
        let count = model
            .terms
            .keys()
            .next_back()
            .map_or(0, |term| term.0 as usize + 1);
        Self((0..count).map(|_| OnceLock::new()).collect())
    }
}

/// The rows of a term-track model as a [`WireSource`], with the decoded rows of each term kept
/// after the first use.
pub struct ModelSource<'a> {
    model: &'a Model,
    structure: &'a dyn Structure,
    /// The decoded terms, one slot per term number of the model, read without a lock once set.
    terms: ModelWiringRows,
    named_net_ancestry: Option<&'a super::scoped::net_bindings::NamedNetAncestry>,
}

impl<'a> ModelSource<'a> {
    pub fn new(model: &'a Model, structure: &'a dyn Structure) -> Self {
        Self {
            model,
            structure,
            terms: ModelWiringRows::new(model),
            named_net_ancestry: None,
        }
    }

    pub(super) fn term_label(&self, term: TermKey) -> &str {
        &self.model.terms[&term].label
    }

    pub(super) fn first_term_placement(&self, term: TermKey) -> Option<String> {
        self.model.family_path_at(term, 0).ok().flatten()
    }

    pub(crate) fn with_rows(
        model: &'a Model,
        structure: &'a dyn Structure,
        rows: &ModelWiringRows,
    ) -> Self {
        Self {
            model,
            structure,
            terms: ModelWiringRows(Arc::clone(&rows.0)),
            named_net_ancestry: None,
        }
    }

    pub(crate) fn with_named_net_ancestry(
        mut self,
        ancestry: &'a super::scoped::net_bindings::NamedNetAncestry,
    ) -> Self {
        self.named_net_ancestry = Some(ancestry);
        self
    }

    /// The pins of a part's cable face, or all its pins when the face is empty.
    pub(crate) fn pins_binding_to(&self, term: TermKey, face: &str) -> Result<Vec<LocalPin>> {
        Ok(self
            .data(term)?
            .faces
            .iter()
            .filter(|(id, row)| {
                face.is_empty() || escape(row.face.as_deref().unwrap_or(id)) == face
            })
            .map(|(_, row)| LocalPin(row.pin))
            .collect())
    }

    /// The pins at an exact terminal, or all the terminals of the part.
    pub(crate) fn pins_named(&self, term: TermKey, terminal: &str) -> Result<Vec<LocalPin>> {
        let data = self.data(term)?;
        if terminal.is_empty() {
            // The complete part reader still exposes the saved face iteration.
            return Ok(data.faces.values().map(|row| LocalPin(row.pin)).collect());
        }
        let by_name = data.terminal_pins.get_or_init(|| {
            data.faces
                .iter()
                .map(|(id, row)| (escape(id), LocalPin(row.pin)))
                .collect()
        });
        Ok(by_name.get(terminal).copied().into_iter().collect())
    }

    fn cable_row(&self, term: TermKey, cell: LocalCell, path: &str) -> Result<CableRow> {
        let key = RowKey {
            term,
            table: Table::Cables,
            key: self.render_cell(term, cell),
        };
        let row = self
            .model
            .rows
            .get(&key)
            .with_context(|| format!("cable {path} has no Cables row"))?;
        Ok(serde_json::from_value(row.clone())?)
    }

    pub(super) fn has_internal_contacts(&self, term: TermKey) -> Result<bool> {
        Ok(self
            .data(term)?
            .faces
            .values()
            .any(|pin| pin.connector.is_some()))
    }

    /// Read only persisted contact declarations. Unspecified soldered ends make no mating claim.
    pub(super) fn internal_end_faces(
        &self,
        placement: &[LocalCell],
        path: &str,
        catalog: &fabric_model::connector_geometry::CheckedConnectorCatalog,
    ) -> Result<Vec<EndFace>> {
        let ex = Expander {
            src: self,
            root: self.root(),
        };
        let data = self.data(ex.term_of(placement))?;
        let mut faces = Vec::new();
        for (pin, id) in data.terminal_ids.iter().enumerate() {
            let Some(own) = data
                .faces
                .get(id)
                .and_then(|face| face.connector.as_deref())
            else {
                continue;
            };
            let nets = wiring::net_ends(
                self,
                ex.root,
                &Pinned {
                    chain: placement.to_vec(),
                    pin: LocalPin(pin as u32),
                },
            )?
            .context("internal link terminal has no net")?;
            let mut peers = nets.iter().filter(|end| {
                !matches!(
                    end.kind,
                    ComponentKind::Cable | ComponentKind::InternalLink | ComponentKind::ServiceLink
                )
            });
            let peer = peers.next().context("internal link terminal has no peer")?;
            ensure!(
                peers.next().is_none(),
                "internal link terminal has more than one peer"
            );
            let connector = |pin: &Pinned| -> Result<Option<String>> {
                let data = self.data(ex.term_of(&pin.chain))?;
                Ok(data
                    .terminal_ids
                    .get(pin.pin.0 as usize)
                    .and_then(|id| data.faces.get(id))
                    .and_then(|face| face.connector.clone()))
            };
            let mut face = None;
            if let Some(outer) = &peer.outer {
                if self
                    .kind(ex.term_of(&outer.chain))?
                    .is_some_and(ComponentKind::is_device)
                {
                    face = connector(outer)?;
                }
            }
            if face.is_none() {
                face = connector(&peer.leaf)?;
            }
            let at = format!(
                "{}/{}",
                render_chain(self, ex.root, &peer.leaf.chain),
                self.terminal_id(ex.term_of(&peer.leaf.chain), peer.leaf.pin)?
            );
            faces.extend(crate::verilog_internal::end_face_of(
                at,
                face.as_deref(),
                path,
                id,
                own,
                catalog.mates_itself(own),
            ));
        }
        Ok(faces)
    }

    fn data(&self, term: TermKey) -> Result<Held<'_, TermData>> {
        let slot = self.terms.0.get(term.0 as usize);
        if let Some(data) = slot.and_then(OnceLock::get) {
            return Ok(Held::Borrowed(data));
        }
        let (kind, pins, exports) = match self.model.rows_of(term, Table::Nets).next() {
            Some((_, row)) => decode_nets(row)?,
            None => (None, PinsOf::default(), ExportMap::new()),
        };
        let mut terminal_ids: Vec<String> = Vec::new();
        let mut put = |pin: u32, id: &str| {
            if terminal_ids.len() <= pin as usize {
                terminal_ids.resize(pin as usize + 1, String::new());
            }
            terminal_ids[pin as usize] = id.to_owned();
        };
        let mut faces = HashMap::new();
        for (id, row) in self.model.rows_of(term, Table::Faces) {
            let face: FaceRow = serde_json::from_value(row.clone())?;
            put(face.pin, id);
            faces.insert(id.to_owned(), face);
        }
        let cable = self
            .model
            .rows_of(term, Table::CableTypes)
            .next()
            .map(|(_, row)| serde_json::from_value::<CableTypeRow>(row.clone()))
            .transpose()?
            .map(Arc::new);
        if let Some(cable) = &cable {
            for (pin, id) in cable.terminals.iter().enumerate() {
                put(pin as u32, id);
            }
        }
        let power = self
            .model
            .rows_of(term, Table::PowerParts)
            .next()
            .map(|(_, row)| serde_json::from_value(row.clone()))
            .transpose()?
            .map(Arc::new);
        let passive = self
            .model
            .rows_of(term, Table::PassiveMaps)
            .next()
            .map(|(_, row)| serde_json::from_value::<PassiveRow>(row.clone()))
            .transpose()?;
        let partner = cable.as_ref().map(|cable| {
            let mut partner = HashMap::new();
            let mut join = |a: u32, b: u32| {
                partner.insert(a, b);
                partner.insert(b, a);
            };
            match &cable.harness {
                None => {
                    for (lane, to) in cable.lane_map.iter().enumerate() {
                        join(cable.ends[0].pins[lane], cable.ends[1].pins[*to]);
                    }
                }
                Some(harness) => {
                    let pin_of = |name: &str, pair: usize| -> Option<u32> {
                        let end = cable.ends.iter().find(|e| e.name == name)?;
                        end.pins.get(pair).copied()
                    };
                    for leg in &harness.legs {
                        if let (Some(a), Some(b)) = (
                            pin_of(&cable.ends[0].name, leg.from_pair),
                            pin_of(&leg.to_terminal, leg.to_pair),
                        ) {
                            join(a, b);
                        }
                    }
                }
            }
            partner
        });
        let across = passive.as_ref().map(|map| {
            let mut across = HashMap::new();
            for (i, j) in map.mapping.iter().enumerate() {
                let (f, b) = (map.front[i], map.back[*j as usize]);
                across.insert(f, b);
                across.insert(b, f);
            }
            across
        });
        let data = Arc::new(TermData {
            partner,
            across,
            kind,
            pins: Arc::new(pins),
            exports: Arc::new(exports),
            terminal_ids,
            terminal_pins: OnceLock::new(),
            faces,
            cable,
            power,
            passive,
        });
        // A term decoded by two threads at once keeps the first; the two are the same value. A term
        // the model has no entry for is decoded again on every call.
        Ok(match slot {
            Some(slot) => Held::Borrowed(slot.get_or_init(|| data)),
            None => Held::Shared(data),
        })
    }
}

/// The first cabled placements of one switch pin in structural port order.
/// A locally closed route proves its presence at every placement of the holder.
/// The independent degree count must account for exactly these placements.
pub fn locally_cabled_pin_samples(
    model: &Model,
    switch: TermKey,
    terminal: &str,
    count: u128,
    limit: usize,
) -> Result<Option<Vec<Vec<u32>>>> {
    if !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
        || model.terms.values().any(|term| term.variant_of.is_some())
    {
        return Ok(None);
    }
    let source = ModelSource::new(model, model);
    let pins = source.pins_named(switch, terminal)?;
    let [pin] = pins.as_slice() else {
        return Ok(None);
    };
    const MAX_FRONTIER: usize = 4096;
    let mut frontier: Vec<(TermKey, Vec<LocalCell>)> = Vec::new();
    for (&holder, cells) in &model.cells {
        for (slot, _) in cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| cell.child == switch)
        {
            frontier.push((holder, vec![LocalCell(u32::try_from(slot)?)]));
        }
    }
    let mut found = 0u128;
    let mut samples = BTreeSet::new();
    while let Some((holder, chain)) = frontier.pop() {
        let start = Pinned {
            chain: chain.clone(),
            pin: *pin,
        };
        let mut closed_here = false;
        let mut expand_up = false;
        if wiring::terminal_net_closes_in(&source, holder, &start.chain, *pin)? {
            match wiring::lane_path_from(&source, holder, &start) {
                Ok(Some(path)) => {
                    let mut closed = true;
                    for step in &path.steps {
                        if let wiring::Step::Segment { cable, from, to } = step {
                            closed &=
                                wiring::terminal_net_closes_in(&source, holder, cable, *from)?
                                    && wiring::terminal_net_closes_in(&source, holder, cable, *to)?;
                        }
                    }
                    if closed {
                        closed_here = true;
                    } else {
                        expand_up = true;
                    }
                }
                Ok(None) => {}
                Err(_) => {
                    expand_up = true;
                }
            }
        } else {
            expand_up = true;
        }
        if closed_here {
            let Some(&copies) = model.placement_counts.get(&holder) else {
                return Ok(None);
            };
            if model.contexts.count(holder.0, 0).ok() != Some(copies) {
                return Ok(None);
            }
            found += copies;
            for mut prefix in model.contexts.chains(holder.0, 0).take(limit) {
                prefix.extend(chain.iter().map(|c| c.0));
                samples.insert(prefix);
                if samples.len() > limit {
                    samples.pop_last();
                }
            }
        } else if expand_up && holder != model.root {
            for (&parent, pcells) in &model.cells {
                for (pslot, _) in pcells
                    .iter()
                    .enumerate()
                    .filter(|(_, cell)| cell.child == holder)
                {
                    if frontier.len() >= MAX_FRONTIER {
                        return Ok(None);
                    }
                    let mut next = Vec::with_capacity(chain.len() + 1);
                    next.push(LocalCell(u32::try_from(pslot)?));
                    next.extend_from_slice(&chain);
                    frontier.push((parent, next));
                }
            }
        }
    }
    Ok(
        (found == count && samples.len() as u128 == count.min(limit as u128))
            .then(|| samples.into_iter().collect()),
    )
}

/// A positive proof that no cable can contact an authored passive lane. One
/// net coordinate is shared by every placement with the same parent wiring.
pub fn saved_passive_routes_are_inactive(model: &Model) -> Result<bool> {
    if super::power_budget::conductor_variant_terms(model).is_none() {
        return Ok(false);
    }
    let source = ModelSource::new(model, model);
    let parents = super::board::Parents::of(&source);
    let mut visited = BTreeSet::new();
    for &term in parents.terms() {
        if model.rows_of(term, Table::Nets).count() != usize::from(term != model.root) {
            return Ok(false);
        }
        // An outer terminal could otherwise hide a cable mate through an
        // exported passive face rather than through an enclosing net stub.
        for &pin in source.exports(term)?.keys() {
            let leaf = canonical(
                &source,
                term,
                &Pinned {
                    chain: Vec::new(),
                    pin: LocalPin(pin),
                },
            )?;
            let leaf_term = source.term_at(term, &leaf.chain);
            if source
                .data(leaf_term)?
                .passive
                .as_ref()
                .is_some_and(|panel| {
                    panel.front.contains(&leaf.pin.0) || panel.back.contains(&leaf.pin.0)
                })
            {
                return Ok(false);
            }
        }
        let data = source.data(term)?;
        let Some(passive) = &data.passive else {
            if data.kind == Some(ComponentKind::Panel) {
                return Ok(false);
            }
            continue;
        };
        for (parent, cell) in parents.edges_of(term) {
            let pins = source.pins(parent)?;
            for &pin in passive.front.iter().chain(&passive.back) {
                if let Some((net, offset)) = pins.net_of_pin(cell, LocalPin(pin)) {
                    if !passive_net_has_no_cable(
                        &source,
                        &parents,
                        (parent, net, offset),
                        &mut visited,
                    )? {
                        return Ok(false);
                    }
                }
            }
        }
    }
    Ok(true)
}

fn passive_net_has_no_cable(
    source: &ModelSource<'_>,
    parents: &super::board::Parents,
    (term, net, offset): (TermKey, LocalNet, u64),
    visited: &mut BTreeSet<(TermKey, LocalNet, u64)>,
) -> Result<bool> {
    if !visited.insert((term, net, offset)) {
        return Ok(true);
    }
    for (chain, pin) in wiring::resolve_net_in(source, term, net, offset)? {
        let attached = source.term_at(term, &chain);
        let leaf = canonical(source, term, &Pinned { chain, pin })?;
        let leaf_term = source.term_at(term, &leaf.chain);
        for part in [attached, leaf_term] {
            let data = source.data(part)?;
            if data.kind == Some(ComponentKind::Cable) || data.cable.is_some() {
                return Ok(false);
            }
        }
    }
    for (parent, cell) in parents.edges_of(term) {
        if let Some((net, offset)) = source.pins(parent)?.net_above(cell, net, offset) {
            if !passive_net_has_no_cable(source, parents, (parent, net, offset), visited)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

impl super::power::PartSource for ModelSource<'_> {
    fn terminal_count(&self, term: TermKey) -> Result<usize> {
        Ok(self.data(term)?.terminal_ids.len())
    }
    fn power_part(
        &self,
        term: TermKey,
    ) -> Result<Option<Arc<fabric_model::conductors::PowerPart>>> {
        Ok(self.data(term)?.power.clone())
    }
}

impl Structure for ModelSource<'_> {
    fn root(&self) -> TermKey {
        self.structure.root()
    }
    fn child(&self, term: TermKey, cell: LocalCell) -> TermKey {
        self.structure.child(term, cell)
    }
    fn render_cell(&self, term: TermKey, cell: LocalCell) -> String {
        self.structure.render_cell(term, cell)
    }
    fn cell_count(&self, term: TermKey) -> usize {
        self.structure.cell_count(term)
    }
}

impl WireSource for ModelSource<'_> {
    fn named_net_above(
        &self,
        parent: TermKey,
        cell: LocalCell,
        net: LocalNet,
        offset: u64,
    ) -> Result<Option<(LocalNet, u64)>> {
        let physical = self.pins(parent)?.net_above(cell, net, offset);
        let Some(ancestry) = self.named_net_ancestry else {
            return Ok(physical);
        };
        if physical.is_some() {
            return Ok(physical);
        }
        match ancestry.parent(parent, cell, net, offset) {
            Some(declared) => Ok(declared),
            None => {
                ensure!(
                    !ancestry.exits(self.child(parent, cell), net, offset),
                    "saved named wire has no crossing at term {} cell {}",
                    parent.0,
                    cell.0
                );
                Ok(None)
            }
        }
    }

    fn named_net_has_exit(&self, term: TermKey, net: LocalNet, offset: u64) -> Result<bool> {
        Ok(super::wiring::net_has_stub(&*self.pins(term)?, net, offset)
            || self
                .named_net_ancestry
                .is_some_and(|ancestry| ancestry.exits(term, net, offset)))
    }

    fn pins(&self, term: TermKey) -> Result<Held<'_, PinsOf>> {
        Ok(match self.data(term)? {
            Held::Borrowed(data) => Held::Borrowed(&*data.pins),
            Held::Shared(data) => Held::Shared(Arc::clone(&data.pins)),
        })
    }
    fn exports(&self, term: TermKey) -> Result<Held<'_, ExportMap>> {
        Ok(match self.data(term)? {
            Held::Borrowed(data) => Held::Borrowed(&*data.exports),
            Held::Shared(data) => Held::Shared(Arc::clone(&data.exports)),
        })
    }
    fn kind(&self, term: TermKey) -> Result<Option<ComponentKind>> {
        Ok(self.data(term)?.kind)
    }
    fn terminal_id(&self, term: TermKey, pin: LocalPin) -> Result<String> {
        let data = self.data(term)?;
        data.terminal_ids
            .get(pin.0 as usize)
            .filter(|id| !id.is_empty())
            .cloned()
            .with_context(|| format!("the rows of term {} hold no terminal {}", term.0, pin.0))
    }
    fn cable_partner(&self, term: TermKey, pin: LocalPin) -> Result<Option<LocalPin>> {
        let data = self.data(term)?;
        let partner = data
            .partner
            .as_ref()
            .context("a cable type has lane maps")?;
        Ok(partner.get(&pin.0).map(|p| LocalPin(*p)))
    }
    fn panel_across(&self, term: TermKey, pin: LocalPin) -> Result<Option<LocalPin>> {
        let data = self.data(term)?;
        let across = data
            .across
            .as_ref()
            .context("a panel type has a wiring map")?;
        Ok(across.get(&pin.0).map(|p| LocalPin(*p)))
    }
}

// ---------------------------------------------------------------------------------------------
// expand_routes

/// The flat route collections the term-track rows stand for, in the flat order.
#[derive(Debug, Clone)]
pub struct Routes {
    pub connections: Vec<ConnectionDef>,
    pub connectors: Vec<ConnectorDef>,
    pub cable_assemblies: Vec<CableAssemblyDef>,
    pub end_faces: Vec<EndFace>,
    pub binary_cable_position_maps: BTreeMap<String, BinaryCablePositionMap>,
    /// One per connection, in connection order; `resources` are those of the annotated cable a route
    /// is exactly (4b.5d).
    pub fabric_links: Vec<InternalFabricLink>,
    /// The terminals cables end on that are no fabric port, as `<owner path>/<terminal id>`.
    pub terminal_ends: BTreeSet<String>,
}

impl Routes {
    /// Replace the route tables derived from the checked cable and panel connections.
    pub(crate) fn apply_to(self, fabric: &mut fabric_model::FabricDef) {
        fabric.connections = self.connections;
        fabric.connectors = self.connectors;
        fabric.cable_assemblies = self.cable_assemblies;
        fabric.end_faces = self.end_faces;
        fabric.binary_cable_position_maps = self.binary_cable_position_maps;
        if let Some(topology) = &mut fabric.internal_topology {
            topology.fabric_links = self.fabric_links;
        }
    }
}

/// Cables expanded together on one thread by [`build_routes`].
const CABLE_CHUNK: usize = 256;

/// One cable or panel placement found by the walk.
struct Placed {
    path: String,
    chain: Vec<LocalCell>,
}

/// A resolved lane end: the flat port string, the outer terminal and the leaf behind it.
struct Resolved {
    port: String,
    outer: Pinned,
    leaf: Pinned,
    device: bool,
}

/// The face a resolved end mates: the part the face belongs to (a device, a panel or the leaf), its
/// terminal id and row, and the leaf's own row.
struct FaceOf {
    owner: String,
    terminal: String,
    kind: ComponentKind,
    row: FaceRow,
    leaf_row: FaceRow,
}

struct Expander<'a> {
    src: &'a ModelSource<'a>,
    root: TermKey,
}

impl Expander<'_> {
    fn term_of(&self, chain: &[LocalCell]) -> TermKey {
        self.src.term_at(self.root, chain)
    }

    fn face_row(&self, part: &[LocalCell], pin: LocalPin) -> Result<(String, FaceRow)> {
        let term = self.term_of(part);
        let id = self.src.terminal_id(term, pin)?;
        let row = self
            .src
            .data(term)?
            .faces
            .get(&id)
            .cloned()
            .with_context(|| format!("no Faces row for terminal {id} of a part"))?;
        Ok((id, row))
    }

    /// The ends on the net of one lane end of the cable at `cable`: the terminal the row names, or
    /// the net found through the stub, without the cable itself and the relations that are no
    /// ends.
    fn peers(&self, cable: &[LocalCell], end: &EndRow) -> Result<Vec<Attached>> {
        if end.exits.is_empty() {
            // The net does not leave the term: its one end is the terminal the row names.
            let Some((cells, pin)) = &end.terminal else {
                return Ok(Vec::new());
            };
            let mut chain = cable[..cable.len() - 1].to_vec();
            chain.extend(cells.iter().map(|c| LocalCell(*c)));
            let outer = Pinned {
                chain,
                pin: LocalPin(*pin),
            };
            let leaf = canonical(self.src, self.root, &outer)?;
            let kind = self
                .src
                .kind(self.term_of(&leaf.chain))?
                .context("a terminal of a module with no specification")?;
            return Ok(vec![Attached {
                leaf,
                kind,
                outer: Some(outer),
            }]);
        }
        let (port, bit) = &end.exits[0];
        let ends = net_ends_from_stub(self.src, self.root, cable, port, *bit)?
            .with_context(|| format!("port {port} bit {bit} reaches no net of its term"))?;
        Ok(ends
            .into_iter()
            .filter(|e| e.leaf.chain != cable && is_end(e.kind))
            .collect())
    }

    /// The resolved end of one lane: exactly one peer for a plain cable, at most one for a harness
    /// (`None`: a dark leg).
    fn resolve(
        &self,
        path: &str,
        cable: &[LocalCell],
        terminal_id: &str,
        end: &EndRow,
        harness: bool,
    ) -> Result<Option<Resolved>> {
        let peers = self.peers(cable, end)?;
        ensure!(
            if harness {
                peers.len() <= 1
            } else {
                peers.len() == 1
            },
            "{}",
            if harness {
                crate::verilog::endpoint_count_message(
                    &format!("cable harness {path}/{}", escape(terminal_id)),
                    "at most",
                    peers.len(),
                )
            } else {
                crate::verilog::endpoint_count_message(
                    &format!("cable {path}/{terminal_id}"),
                    "exactly",
                    peers.len(),
                )
            }
        );
        let Some(peer) = peers.into_iter().next() else {
            return Ok(None);
        };
        let outer = peer.outer.with_context(|| {
            crate::verilog::no_external_port_message(
                path,
                &render_chain(self.src, self.root, &peer.leaf.chain),
                harness,
            )
        })?;
        let device = self
            .src
            .kind(self.term_of(&outer.chain))?
            .is_some_and(|device_kind| device_kind.is_device());
        Ok(Some(Resolved {
            port: render_terminal(self.src, self.root, &outer)?,
            outer,
            leaf: peer.leaf,
            device,
        }))
    }

    /// The face the end mates (RT-ARCH-766 F13): the exporting device's face, else the part's own.
    fn face_of(&self, resolved: &Resolved) -> Result<FaceOf> {
        let at = if resolved.device {
            &resolved.outer
        } else {
            &resolved.leaf
        };
        let (terminal, row) = self.face_row(&at.chain, at.pin)?;
        let (_, leaf_row) = self.face_row(&resolved.leaf.chain, resolved.leaf.pin)?;
        Ok(FaceOf {
            owner: render_chain(self.src, self.root, &at.chain),
            terminal,
            kind: self
                .src
                .kind(self.term_of(&at.chain))?
                .context("a face of a module with no specification")?,
            row,
            leaf_row,
        })
    }

    /// The face of the carrier that exports the physical terminal a resolved end lands on
    /// (`verilog_harness::carrier_face`, RT-ARCH-741): the nearest enclosing part that is no
    /// device and no panel and whose lane-grouped terminal exports that terminal. Only the
    /// ancestors of the part are read, and only their own terminals.
    fn carrier_face_of(&self, resolved: &Resolved) -> Result<Option<FaceOf>> {
        let chip = &resolved.leaf;
        let (_, leaf_row) = self.face_row(&chip.chain, chip.pin)?;
        for depth in (1..chip.chain.len()).rev() {
            let above = &chip.chain[..depth];
            let term = self.term_of(above);
            let Some(kind) = self.src.kind(term)? else {
                continue;
            };
            if kind.is_device() || kind == ComponentKind::Panel {
                return Ok(None);
            }
            let mut terminals: Vec<(String, FaceRow)> = self
                .src
                .data(term)?
                .faces
                .iter()
                .filter(|(_, row)| row.face.is_some())
                .map(|(id, row)| (id.clone(), row.clone()))
                .collect();
            terminals.sort_by_key(|(_, row)| row.pin);
            for (id, row) in terminals {
                let at = Pinned {
                    chain: above.to_vec(),
                    pin: LocalPin(row.pin),
                };
                if canonical(self.src, self.root, &at)? == *chip {
                    return Ok(Some(FaceOf {
                        owner: render_chain(self.src, self.root, above),
                        terminal: id,
                        kind,
                        row,
                        leaf_row: leaf_row.clone(),
                    }));
                }
            }
        }
        Ok(None)
    }

    /// Whether the outer terminal of an end is a port of a device or a panel.
    fn is_fabric_port(&self, resolved: &Resolved) -> Result<bool> {
        Ok(self
            .face_row(&resolved.outer.chain, resolved.outer.pin)?
            .1
            .fabric_port)
    }
}

/// The cable and panel placements of the structure.
struct Found {
    cables: Vec<Placed>,
    internal_contacts: Vec<Placed>,
    /// Panels that are rack inventory: the ones with lane continuity.
    panels: Vec<Placed>,
    /// Every panel placement (a harness leg handing over at a panel face port carries the harness
    /// identity, whether or not the panel is inventory).
    panel_paths: BTreeSet<String>,
    /// The devices and panels placed, when the walk is asked for them (the unit's scan).
    parts: Vec<Placed>,
}

struct Walker<'a> {
    src: &'a ModelSource<'a>,
    names: HashMap<TermKey, Arc<Vec<String>>>,
    kinds: HashMap<TermKey, Option<ComponentKind>>,
    found: Found,
    /// The cells, spellings and part kinds of the placements above the current one.
    chain: Vec<LocalCell>,
    spelling: Vec<String>,
    above: Vec<Option<ComponentKind>>,
    collect_parts: bool,
    collect_contacts: bool,
    /// Also collect the parts a cable can end on that are no device (RT-ARCH-959): a terminal end
    /// is a boundary terminal of a unit as a device port is.
    with_ends: bool,
}

impl Walker<'_> {
    fn walk(&mut self, term: TermKey) -> Result<()> {
        let names = match self.names.get(&term) {
            Some(names) => Arc::clone(names),
            None => {
                let names: Arc<Vec<String>> = Arc::new(
                    (0..self.src.structure.cell_count(term))
                        .map(|i| self.src.render_cell(term, LocalCell(i as u32)))
                        .collect(),
                );
                self.names.insert(term, Arc::clone(&names));
                names
            }
        };
        for (index, name) in names.iter().enumerate() {
            let cell = LocalCell(index as u32);
            let child = self.src.child(term, cell);
            let kind = match self.kinds.get(&child) {
                Some(kind) => *kind,
                None => {
                    let kind = self.src.kind(child)?;
                    self.kinds.insert(child, kind);
                    kind
                }
            };
            self.chain.push(cell);
            self.spelling.push(name.clone());
            let end_part = self.with_ends
                && kind.is_some_and(|k| {
                    !k.is_device()
                        && k != ComponentKind::Panel
                        && k != ComponentKind::Cable
                        && super::wiring::ends_a_cable(k)
                })
                && !self
                    .above
                    .iter()
                    .any(|k| k.is_some_and(|device_kind| device_kind.is_device()));
            if self.collect_parts
                && (end_part || kind.is_some_and(|k| k.is_device() || k == ComponentKind::Panel))
            {
                self.found.parts.push(Placed {
                    path: self.spelling.join("/"),
                    chain: self.chain.clone(),
                });
            }
            if matches!(kind, Some(ComponentKind::Cable | ComponentKind::Panel)) {
                let placed = Placed {
                    path: self.spelling.join("/"),
                    chain: self.chain.clone(),
                };
                if kind == Some(ComponentKind::Cable) {
                    self.found.cables.push(placed);
                } else {
                    self.found.panel_paths.insert(placed.path.clone());
                    // The nearest enclosing rack makes the panel rack inventory; the nearest
                    // enclosing computer or switch makes it a part of that device and it has no
                    // continuity (`verilog_panels::inventory`).
                    let enclosed = self
                        .above
                        .iter()
                        .rev()
                        .find_map(|k| match k {
                            Some(ComponentKind::Rack) => Some(false),
                            Some(k) if k.is_device() => Some(true),
                            _ => None,
                        })
                        .unwrap_or(false);
                    if !enclosed {
                        self.found.panels.push(placed);
                    }
                }
            }
            if self.collect_contacts
                && kind == Some(ComponentKind::InternalLink)
                && self.src.has_internal_contacts(child)?
            {
                self.found.internal_contacts.push(Placed {
                    path: self.spelling.join("/"),
                    chain: self.chain.clone(),
                });
            }
            if self.src.structure.cell_count(child) > 0 {
                self.above.push(kind);
                self.walk(child)?;
                self.above.pop();
            }
            self.chain.pop();
            self.spelling.pop();
        }
        Ok(())
    }
}

/// Every cable and panel placement of the structure.
fn placements(src: &ModelSource<'_>, root: TermKey) -> Result<Found> {
    placements_below(src, root, &[], false, false, false)
}

/// Every cable and panel placement below the part at `start` (the cells from `root`; empty: the
/// whole structure), and with `collect_parts` its devices and panels.
fn placements_below(
    src: &ModelSource<'_>,
    root: TermKey,
    start: &[LocalCell],
    collect_parts: bool,
    with_ends: bool,
    collect_contacts: bool,
) -> Result<Found> {
    let mut walker = Walker {
        src,
        names: HashMap::new(),
        kinds: HashMap::new(),
        found: Found {
            cables: Vec::new(),
            panels: Vec::new(),
            panel_paths: BTreeSet::new(),
            parts: Vec::new(),
            internal_contacts: Vec::new(),
        },
        chain: start.to_vec(),
        spelling: Vec::new(),
        above: Vec::new(),
        collect_parts,
        collect_contacts,
        with_ends,
    };
    let mut at = root;
    for cell in start {
        walker.spelling.push(src.render_cell(at, *cell));
        at = src.child(at, *cell);
        walker.above.push(src.kind(at)?);
    }
    walker.walk(at)?;
    Ok(walker.found)
}

/// The flat route tables the rows of `model` stand for (RT-ARCH-814 step 4b.5b-1), in the flat
/// order: for each cable instance in path order, its connections, connector rows, assembly and
/// binary map from its type and its resolved ends; then the passive paths composed by the code the
/// flat lowering runs (`verilog_panels::compose_paths`, `name_lane_relations`); the end faces
/// sorted; one fabric link per connection.
///
/// It lists every cable and panel placement, so it is the oracle's tool, never a full-size one.
pub fn expand_routes(model: &Model, structure: &dyn Structure) -> Result<Routes> {
    let src = ModelSource::new(model, structure);
    let root = structure.root();
    let ex = Expander { src: &src, root };
    let mut found = placements_below(&src, root, &[], false, false, true)?;
    let contacts = std::mem::take(&mut found.internal_contacts);
    let mut routes = build_routes(model, &ex, found, false)?;
    if !contacts.is_empty() {
        let mut fabric = fabric_model::FabricDef::default();
        if let Some(authored) = model.root_facts.get("authored_connectors") {
            fabric.authored_connectors = serde_json::from_value(authored.clone())?;
        }
        let catalog = fabric
            .checked_connector_catalog()
            .map_err(anyhow::Error::msg)?;
        for at in contacts {
            routes
                .end_faces
                .extend(src.internal_end_faces(&at.chain, &at.path, &catalog)?);
        }
        routes.end_faces.sort_unstable();
        routes.end_faces.dedup();
    }
    Ok(routes)
}

/// The route tables of exactly the cables at `cables` (cell chains from the root), by the code of
/// [`expand_routes`]: the rows of the connectors of those cables, for a check that reads a few
/// named cables (the fixed routes, RT-ARCH-1025). Its size is that of the cables listed, never of
/// the design. A harness leg that hands over at a panel is not found as such (no panel is listed).
pub fn expand_cable_routes(
    model: &Model,
    structure: &dyn Structure,
    cables: &[Vec<LocalCell>],
) -> Result<Routes> {
    let src = ModelSource::new(model, structure);
    let root = structure.root();
    let ex = Expander { src: &src, root };
    let found = Found {
        cables: cables
            .iter()
            .map(|chain| Placed {
                path: render_chain(&src, root, chain),
                chain: chain.clone(),
            })
            .collect(),
        panels: Vec::new(),
        panel_paths: BTreeSet::new(),
        parts: Vec::new(),
        internal_contacts: Vec::new(),
    };
    build_routes(model, &ex, found, true)
}

/// The route tables of the cables and panels `found` lists: [`expand_routes`] on the whole
/// structure, the unit's scoped listing ([`expand_unit_routes`]) below one placement. With
/// `open`, the segments of a passive path that leaves the listing (a lane whose cable on the far
/// side of a panel is not listed) are dropped before the paths are composed, instead of being
/// refused as dangling: such a path is no connection of the listing.
fn build_routes(model: &Model, ex: &Expander<'_>, found: Found, open: bool) -> Result<Routes> {
    build_route_tables(model, ex, found, open, RouteTables::Full, None)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RouteTables {
    Full,
    Isolation,
}

fn build_route_tables(
    model: &Model,
    ex: &Expander<'_>,
    found: Found,
    open: bool,
    output: RouteTables,
    witnessed: Option<&witnessed_paths::WitnessedRoutes>,
) -> Result<Routes> {
    let src = ex.src;
    let Found {
        mut cables,
        panels,
        panel_paths: all_panels,
        parts: _,
        internal_contacts: _,
    } = found;
    // The flat lowering visits `components`, a map by instance path.
    {
        use rayon::prelude::*;
        cables.par_sort_by(|a, b| a.path.cmp(&b.path));
    }
    let empty = || Routes {
        connections: Vec::new(),
        connectors: Vec::new(),
        cable_assemblies: Vec::new(),
        end_faces: Vec::new(),
        binary_cable_position_maps: BTreeMap::new(),
        fabric_links: Vec::new(),
        terminal_ends: BTreeSet::new(),
    };
    // The cables whose type annotates them with fabric service resources, by path (4b.5d).
    let mut annotated: BTreeMap<String, Vec<String>> = BTreeMap::new();
    // Each cable's rows depend on that cable and the shared rows alone, so the cables run in
    // chunks side by side, each into rows of its own that are joined in cable order: the rows are
    // those of one pass over the cables, and an error is the first one in cable order (a chunk
    // stops at its first, and the chunks are read in order).
    let expand_chunk = |chunk: &[Placed]| -> Result<(Routes, BTreeMap<String, Vec<String>>)> {
        let mut routes = empty();
        let mut annotated = BTreeMap::new();
        for placed in chunk {
            let path = placed.path.as_str();
            let (cell, parent) = (
                *placed.chain.last().expect("a cable cell"),
                &placed.chain[..placed.chain.len() - 1],
            );
            let parent_term = ex.term_of(parent);
            let cable_term = src.child(parent_term, cell);
            let data = src.data(cable_term)?;
            let ty = data
                .cable
                .as_ref()
                .with_context(|| format!("cable {path} has no CableTypes row"))?;
            let row = src.cable_row(parent_term, cell, path)?;
            if output == RouteTables::Full && !ty.service_resources.is_empty() {
                annotated.insert(path.to_owned(), ty.service_resources.clone());
            }
            ensure!(
                row.ends.len() == ty.ends.len(),
                "cable {path}: {} ends in its row, {} in its type",
                row.ends.len(),
                ty.ends.len()
            );
            match &ty.harness {
                Some(harness) => expand_harness(
                    ex,
                    &mut routes,
                    &all_panels,
                    path,
                    placed,
                    ty,
                    harness,
                    &row,
                    output,
                )?,
                None => expand_plain(ex, &mut routes, path, placed, ty, &row, output)?,
            }
        }
        Ok((routes, annotated))
    };
    let parts: Vec<Result<(Routes, BTreeMap<String, Vec<String>>)>> = {
        use rayon::prelude::*;
        cables.par_chunks(CABLE_CHUNK).map(expand_chunk).collect()
    };
    let mut routes = empty();
    for part in parts {
        let (part, notes) = part?;
        routes.connections.extend(part.connections);
        routes.connectors.extend(part.connectors);
        routes.cable_assemblies.extend(part.cable_assemblies);
        routes.end_faces.extend(part.end_faces);
        routes
            .binary_cable_position_maps
            .extend(part.binary_cable_position_maps);
        routes.fabric_links.extend(part.fabric_links);
        routes.terminal_ends.extend(part.terminal_ends);
        annotated.extend(notes);
    }
    // Panel continuity, front and back lane both ways.
    let mut continuity = BTreeMap::new();
    for panel in &panels {
        let term = ex.term_of(&panel.chain);
        let data = src.data(term)?;
        let map = data
            .passive
            .as_ref()
            .with_context(|| format!("panel {} has no PassiveMaps row", panel.path))?;
        let end = |pin: u32| -> Result<String> {
            Ok(format!(
                "{}/{}",
                panel.path,
                escape(&src.terminal_id(term, LocalPin(pin))?)
            ))
        };
        for (i, j) in map.mapping.iter().enumerate() {
            let (front, back) = (end(map.front[i])?, end(map.back[*j as usize])?);
            continuity.insert(front.clone(), back.clone());
            continuity.insert(back, front);
        }
    }
    routes.connections = if let Some(proved) =
        witnessed.and_then(|proof| proof.compose(ex, &cables, &routes, &continuity))
    {
        WITNESSED_ROUTE_COMPOSITIONS.with(|count| count.set(count.get() + 1));
        proved?
    } else {
        if open {
            drop_open_segments(&mut routes.connections, &continuity);
        }
        let open_ends: BTreeSet<String> = routes
            .cable_assemblies
            .iter()
            .flat_map(|assembly| &assembly.terminals)
            .filter(|terminal| {
                terminal.role == fabric_model::cable_assembly::AssemblyTerminalRole::Common
            })
            .filter_map(|terminal| match &terminal.termination {
                fabric_model::cable_assembly::AssemblyTermination::Mated { lane_ports, .. } => {
                    Some(lane_ports.iter().cloned())
                }
                _ => None,
            })
            .flatten()
            .collect();
        crate::verilog_panels::compose_paths(
            std::mem::take(&mut routes.connections),
            &continuity,
            &open_ends,
            &mut crate::verilog_panels::NoPathChecks,
        )?
    };
    crate::verilog_cable_rows::name_lane_relations(&mut routes.connections);
    routes.end_faces.sort();
    routes.end_faces.dedup();
    // The links are a field of the topology view, which exists when any owner, forwarding switch or
    // logical link does (the rows of `TopoInstances` and `TopoHierarchy` are then present).
    if output == RouteTables::Full && model.present.contains(&Table::TopoInstances) {
        routes.fabric_links = routes
            .connections
            .iter()
            .map(|connection| {
                let mut link = crate::verilog_cable_rows::fabric_link_of(connection);
                // A route that is exactly one annotated cable carries its resources.
                if let [only] = connection.segment_cable_ids.as_slice() {
                    if let Some(resources) = annotated.get(only) {
                        link.resources = resources.clone();
                    }
                }
                link
            })
            .collect();
    }
    Ok(routes)
}

thread_local! {
    static WITNESSED_ROUTE_COMPOSITIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn witnessed_route_compositions() -> usize {
    WITNESSED_ROUTE_COMPOSITIONS.with(std::cell::Cell::get)
}

/// The route tables of one placement (the unit, `build::unit`): those of the cables placed below
/// `at`, built by the code of [`expand_routes`], so each row is the whole model's. A row may name
/// something outside `at` (the far end of a cable that leaves it): the caller keeps the rows that
/// close inside. A cable placed outside `at` has a name of its own placement, so no row of one is
/// part of a unit.
pub struct UnitRoutes {
    pub routes: Routes,
    /// The device terminals below `at` whose lane path leaves it (an end, a cable or a panel
    /// outside), as flat port strings.
    pub boundary: Vec<String>,
    /// Every device terminal below `at` that no lane path closed inside it connects: the
    /// boundary and the terminals nothing is cabled to. What is cabled outside differs from one
    /// placement to the next; this does not.
    pub open: Vec<String>,
}

pub fn expand_unit_routes(
    model: &Model,
    structure: &dyn Structure,
    at: &[LocalCell],
) -> Result<UnitRoutes> {
    unit_routes(&ModelSource::new(model, structure), at)
}

/// [`expand_unit_routes`] over a source the caller keeps: the units of many placements of one
/// model decode each term's rows once.
pub fn unit_routes(src: &ModelSource<'_>, at: &[LocalCell]) -> Result<UnitRoutes> {
    let model = src.model;
    let root = src.structure.root();
    let ex = Expander { src, root };
    // A design whose topology lists terminal ends has boundary terminals that are no device's.
    let with_ends = model.rows.iter().any(|(key, value)| {
        key.table == Table::TopoInstances && value.get("fabric_terminals").is_some()
    });
    let mut found = placements_below(src, root, at, true, with_ends, false)?;
    let mut parts = std::mem::take(&mut found.parts);
    // The part at `at` is a device or panel itself when the unit is one (a device with parts).
    if let Some(kind) = src.kind(ex.term_of(at))? {
        if kind.is_device() || kind == ComponentKind::Panel {
            parts.push(Placed {
                path: render_chain(src, root, at),
                chain: at.to_vec(),
            });
        }
    }
    // The boundary: a device terminal below `at` whose lane path ends, or crosses or runs a cable,
    // outside it.
    let inside = |chain: &[LocalCell]| chain.starts_with(at);
    let mut boundary = BTreeSet::new();
    let mut open = BTreeSet::new();
    for part in parts.iter() {
        let term = ex.term_of(&part.chain);
        let device = src
            .kind(term)
            .is_ok_and(|k| k.is_some_and(|device_kind| device_kind.is_device()));
        if src
            .kind(term)
            .is_ok_and(|k| k == Some(ComponentKind::Panel))
        {
            continue;
        }
        for pin in 0..src.data(term)?.terminal_ids.len() {
            let start = Pinned {
                chain: part.chain.clone(),
                pin: LocalPin(pin as u32),
            };
            // A terminal on a net that is no lane (a shared net) starts no path.
            let Ok(Some(path)) = wiring::lane_path(src, &start) else {
                if device {
                    open.insert(render_terminal(src, root, &start)?);
                }
                continue;
            };
            let closed = inside(&path.end.chain)
                && path.steps.iter().all(|step| match step {
                    wiring::Step::Segment { cable, .. } => inside(cable),
                    wiring::Step::Crossing { panel, .. } => inside(panel),
                });
            if !closed {
                let terminal = render_terminal(src, root, &start)?;
                open.insert(terminal.clone());
                boundary.insert(terminal);
            }
        }
    }
    Ok(UnitRoutes {
        routes: build_routes(model, &ex, found, true)?,
        boundary: boundary.into_iter().collect(),
        open: open.into_iter().collect(),
    })
}

/// Drop the segments that end on a panel lane whose other side has no segment in the list, until
/// none is left: what remains composes into paths that start and end on a terminal of the list.
fn drop_open_segments(connections: &mut Vec<ConnectionDef>, continuity: &BTreeMap<String, String>) {
    loop {
        let ends: BTreeSet<&str> = connections
            .iter()
            .flat_map(|c| [c.src_path.as_str(), c.dst_path.as_str()])
            .collect();
        let open = |connection: &ConnectionDef| {
            [&connection.src_path, &connection.dst_path]
                .into_iter()
                .any(|end| {
                    continuity
                        .get(end.as_str())
                        .is_some_and(|partner| !ends.contains(partner.as_str()))
                })
        };
        let keep: Vec<bool> = connections.iter().map(|c| !open(c)).collect();
        if keep.iter().all(|k| *k) {
            return;
        }
        let mut keep = keep.into_iter();
        connections.retain(|_| keep.next().expect("one flag each"));
    }
}

fn expand_plain(
    ex: &Expander<'_>,
    routes: &mut Routes,
    path: &str,
    placed: &Placed,
    ty: &CableTypeRow,
    row: &CableRow,
    output: RouteTables,
) -> Result<()> {
    let lanes = ty.ends[0].pins.len();
    let mut endpoints: Vec<Vec<String>> = Vec::new();
    let mut faces = Vec::new();
    for (end_type, ends) in ty.ends.iter().zip(&row.ends) {
        let own = end_type.connector.as_str();
        let mut lane_endpoints = Vec::new();
        let mut face: Option<String> = None;
        for (lane, (pin, end)) in end_type.pins.iter().zip(ends).enumerate() {
            let terminal = &ty.terminals[*pin as usize];
            let resolved = ex
                .resolve(path, &placed.chain, terminal, end, false)?
                .expect("a plain cable end has exactly one peer");
            let at = ex.face_of(&resolved)?;
            let connector = at
                .row
                .connector
                .as_deref()
                .or(at.leaf_row.connector.as_deref());
            let bind = match &at.row.face {
                Some(id) => {
                    ensure!(
                        at.row.lanes == Some(lanes as u32) && at.row.lane == Some(lane as u32),
                        "{}",
                        crate::verilog_cable_rows::lane_face_message(
                            path,
                            lane,
                            &at.owner,
                            &at.terminal
                        )
                    );
                    format!("{}/{}", at.owner, escape(id))
                }
                None => {
                    ensure!(
                        lanes == 1,
                        "{}",
                        crate::verilog_cable_rows::whole_face_message(
                            path,
                            &at.owner,
                            &at.terminal
                        )
                    );
                    resolved.port.clone()
                }
            };
            ensure!(
                face.get_or_insert_with(|| bind.clone()) == &bind,
                "{}",
                crate::verilog_cable_rows::spans_faces_message(path)
            );
            let fabric_port = ex.is_fabric_port(&resolved)?;
            if output == RouteTables::Full {
                if !fabric_port {
                    routes.terminal_ends.insert(resolved.port.clone());
                }
                routes
                    .end_faces
                    .extend(crate::verilog_internal::end_face_of(
                        format!("{}/{}", at.owner, at.terminal),
                        connector,
                        path,
                        terminal,
                        own,
                        end_type.mates_itself,
                    ));
            }
            lane_endpoints.push(resolved.port);
        }
        endpoints.push(lane_endpoints);
        faces.push(face.context("cable end has no lanes")?);
    }
    if output == RouteTables::Full {
        for (end_type, face) in ty.ends.iter().zip(&faces) {
            routes
                .connectors
                .push(crate::verilog_cable_rows::connector_row(
                    path,
                    &end_type.name,
                    &end_type.connector,
                    face,
                    ty.length_nm,
                    ty.part.clone(),
                    ty.medium,
                ));
        }
    }
    if let Some(map) = &ty.binary_map {
        let absolute = absolutize(serde_json::to_value(map)?, path);
        let placed = serde_json::from_value(absolute)?;
        if output == RouteTables::Full {
            routes
                .binary_cable_position_maps
                .insert(path.to_owned(), placed);
        }
    }
    routes
        .connections
        .extend(crate::verilog_cable_rows::lane_connections(
            path,
            [&endpoints[0], &endpoints[1]],
            &ty.lane_map,
            &crate::verilog_cable_rows::LaneFacts {
                positions: ty.lane_positions,
                length: ty.length_nm,
                length_unknown: &ty.length_unknown,
                medium: ty.medium,
                polarity: ty.polarity,
            },
        ));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn expand_harness(
    ex: &Expander<'_>,
    routes: &mut Routes,
    panel_paths: &BTreeSet<String>,
    path: &str,
    placed: &Placed,
    ty: &CableTypeRow,
    harness: &HarnessType,
    row: &CableRow,
    output: RouteTables,
) -> Result<()> {
    // Each end's lanes: `None` for a dark lane.
    let mut resolved: Vec<Vec<Option<Resolved>>> = Vec::new();
    for (end_type, ends) in ty.ends.iter().zip(&row.ends) {
        let mut lanes = Vec::new();
        for (pin, end) in end_type.pins.iter().zip(ends) {
            let terminal = &ty.terminals[*pin as usize];
            lanes.push(ex.resolve(path, &placed.chain, terminal, end, true)?);
        }
        resolved.push(lanes);
    }
    // A lane face of the harness mates one whole device face, lane i to lane i; it is either
    // wholly mated or (for a branch) wholly dark.
    let carried_ends = std::cell::RefCell::new(BTreeSet::<String>::new());
    let whole_face = |role: &str, index: usize| -> Result<Option<(String, Vec<String>)>> {
        let lanes = &resolved[index];
        if lanes.iter().all(Option::is_none) {
            return Ok(None);
        }
        let mut lane_ports = Vec::new();
        let mut face: Option<String> = None;
        let mut carried = false;
        for (lane, peer) in lanes.iter().enumerate() {
            let lane_id = &ty.terminals[ty.ends[index].pins[lane] as usize];
            let peer = peer.as_ref().with_context(|| {
                format!(
                    "cable harness {path} {role} is partly mated: lane {} has no device face",
                    escape(lane_id)
                )
            })?;
            let mut at = ex.face_of(peer)?;
            // RT-ARCH-741: a face wider than the device face the lane ends on (a harness lane
            // group that spans several devices of one carrier) mates the face of the carrier
            // that exports those lanes to the devices.
            let fits = at.row.face.is_some() && at.row.lanes == Some(lanes.len() as u32);
            if !fits {
                if let Some(carrier) = ex.carrier_face_of(peer)? {
                    at = carrier;
                }
            }
            ensure!(
                !matches!(
                    at.kind,
                    ComponentKind::NetworkAsic | ComponentKind::NicController
                ),
                "unsupported composed path through cable assembly {path}: {}/{} is a {:?}, not a device or panel face",
                at.owner,
                at.terminal,
                at.kind
            );
            let connector = at
                .row
                .connector
                .as_deref()
                .or(at.leaf_row.connector.as_deref());
            ensure!(
                connector.is_some() && connector == Some(ty.ends[index].connector.as_str()),
                "incompatible or missing connector at {}/{} for cable harness {path}",
                at.owner,
                at.terminal
            );
            carried = !(at.kind.is_device() || matches!(at.kind, ComponentKind::Panel));
            let Some(id) = &at.row.face else {
                bail!(
                    "cable harness {path} {role} requires a whole lane face at {}/{}",
                    at.owner,
                    at.terminal
                );
            };
            ensure!(
                at.row.lanes == Some(lanes.len() as u32) && at.row.lane == Some(lane as u32),
                "cable harness {path} {role} lane {lane} must mate the same lane of one whole face at {}/{}",
                at.owner,
                at.terminal
            );
            let bind = format!("{}/{}", at.owner, escape(id));
            ensure!(
                face.get_or_insert_with(|| bind.clone()) == &bind,
                "cable harness {path} {role} spans several physical faces"
            );
            lane_ports.push(peer.port.clone());
        }
        let face = face.context("lane face has no lanes")?;
        // A carrier has no port of its own in the fabric: its face is a terminal of the carrier,
        // a vertex of its own that the lanes' device ports hang off (RT-ARCH-956).
        if output == RouteTables::Full && carried && face != lane_ports[0] {
            carried_ends.borrow_mut().insert(face.clone());
        }
        Ok(Some((face, lane_ports)))
    };
    let (common_face, common_ports) = whole_face("common face", 0)?
        .with_context(|| crate::verilog_harness::missing_common_face(path))?;
    let mut assembly = harness.template.clone();
    assembly.id = path.to_owned();
    assembly.terminals[0].termination = AssemblyTermination::Mated {
        bind_port: common_face,
        lane_ports: common_ports.clone(),
    };
    let mut branch_ports: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (index, branch) in harness.branches.iter().enumerate() {
        let (bind, lane_ports, ports) = if branch.grouped {
            let role = format!("branch face {}", escape(&branch.id));
            let Some((bind, lanes)) = whole_face(&role, index + 1)? else {
                continue; // A dark face stays typed Unmated.
            };
            (bind, lanes.clone(), lanes)
        } else {
            let Some(peer) = &resolved[index + 1][0] else {
                continue; // A dark leg stays typed Unmated.
            };
            let at = ex.face_of(peer)?;
            ensure!(
                !matches!(
                    at.kind,
                    ComponentKind::NetworkAsic | ComponentKind::NicController
                ),
                "unsupported composed path through cable assembly {path}: {}/{} is a {:?}, not a device or panel face",
                at.owner,
                at.terminal,
                at.kind
            );
            let connector = at
                .row
                .connector
                .as_deref()
                .or(at.leaf_row.connector.as_deref());
            ensure!(
                connector.is_some() && connector == Some(ty.ends[index + 1].connector.as_str()),
                "incompatible or missing connector at {}/{} for cable harness {path}",
                at.owner,
                at.terminal
            );
            let bind = match (&at.row.face, at.row.lanes) {
                (None, _) => format!("{}/{}", at.owner, escape(&at.terminal)),
                (Some(id), Some(1)) => format!("{}/{}", at.owner, escape(id)),
                (Some(_), _) => bail!(
                    "cable harness {path} branch {} cannot mate one lane of multi-lane face {}/{}; author a branch lane group",
                    escape(&branch.id),
                    at.owner,
                    at.terminal
                ),
            };
            let lane_ports = if branch.single_pair {
                vec![peer.port.clone()]
            } else {
                vec![]
            };
            (bind, lane_ports, vec![peer.port.clone()])
        };
        assembly.terminals[index + 1].termination = AssemblyTermination::Mated {
            bind_port: bind,
            lane_ports,
        };
        branch_ports.insert(branch.id.as_str(), ports);
    }
    let legs: Vec<AssemblyLeg> = harness.legs.iter().map(|leg| leg.at(path)).collect();
    // A port is `owner/terminal`; the owner is everything before the last slash.
    let panel_port = |port: &str| {
        port.rsplit_once('/')
            .is_some_and(|(owner, _)| panel_paths.contains(owner))
    };
    routes
        .connections
        .extend(crate::verilog_cable_rows::leg_connections(
            path,
            &legs,
            &common_ports,
            &branch_ports,
            &assembly.terminals,
            harness.length_nm,
            harness.medium,
            &panel_port,
        )?);
    routes.cable_assemblies.push(assembly);
    if output == RouteTables::Full {
        routes.terminal_ends.extend(carried_ends.into_inner());
    }
    Ok(())
}

/// The route rows of one harness cable placement (RT-ARCH-1013).
pub struct HarnessUnit {
    /// The assembly and its legs; when a lane mates a panel face, also the passive path beyond it
    /// (the cables and panels the legs compose with), composed by the flat code.
    pub routes: Routes,
    /// The panels of the listing, as the flat model holds them.
    pub panels: Vec<fabric_model::PatchPanelDef>,
}

/// The route rows of the harness cable at `chain` (the cells from the root to the cable): the code
/// that lists every cable ([`build_routes`]) runs on a listing of this one, so a fault of its ends
/// has the flat words and the assembly and legs are the flat ones. A lane that mates a panel face
/// lists, besides, the cables and panels of the passive path it continues on, found by tracing the
/// lane from the panel's other face (`wiring::lane_path`); nothing else is listed.
pub fn harness_unit(src: &ModelSource<'_>, chain: &[LocalCell]) -> Result<HarnessUnit> {
    harness_units(src, [chain])
}

/// Resolve the selected assemblies and the union of their passive continuations.
pub(super) fn harness_units<'a>(
    src: &ModelSource<'_>,
    chains: impl IntoIterator<Item = &'a [LocalCell]>,
) -> Result<HarnessUnit> {
    let root = src.structure.root();
    let ex = Expander { src, root };
    let mut cables: BTreeMap<String, Placed> = BTreeMap::new();
    let mut panel_chains: BTreeMap<String, Vec<LocalCell>> = BTreeMap::new();
    for chain in chains {
        let path = render_chain(src, root, chain);
        let (cell, parent) = chain.split_last().context("a cable cell")?;
        let parent_term = ex.term_of(parent);
        let cable_term = src.child(parent_term, *cell);
        let ty = src
            .data(cable_term)?
            .cable
            .clone()
            .with_context(|| format!("cable {path} has no CableTypes row"))?;
        let row = src.cable_row(parent_term, *cell, &path)?;
        ensure!(ty.harness.is_some(), "cable {path} is no harness");
        cables.insert(
            path.clone(),
            Placed {
                path: path.clone(),
                chain: chain.to_vec(),
            },
        );
        for (end_type, ends) in ty.ends.iter().zip(&row.ends) {
            for (pin, end) in end_type.pins.iter().zip(ends) {
                let terminal = &ty.terminals[*pin as usize];
                let Some(resolved) = ex.resolve(&path, chain, terminal, end, true)? else {
                    continue;
                };
                let at = ex.face_of(&resolved)?;
                if at.kind != ComponentKind::Panel {
                    continue;
                }
                let leaf = resolved.leaf;
                panel_chains.insert(render_chain(src, root, &leaf.chain), leaf.chain.clone());
                let panel_type = ex.term_of(&leaf.chain);
                let Some(across) = src.panel_across(panel_type, leaf.pin)? else {
                    continue;
                };
                let from = Pinned {
                    chain: leaf.chain.clone(),
                    pin: across,
                };
                let Some(lane) = wiring::lane_path(src, &from)? else {
                    continue;
                };
                for cable in lane.cables() {
                    let name = render_chain(src, root, cable);
                    cables.entry(name.clone()).or_insert(Placed {
                        path: name,
                        chain: cable.clone(),
                    });
                }
                for step in &lane.steps {
                    if let wiring::Step::Crossing { panel, .. } = step {
                        panel_chains.insert(render_chain(src, root, panel), panel.clone());
                    }
                }
            }
        }
    }
    // The panels the listing holds: rack inventory (the nearest enclosing rack or device decides,
    // as in the walk of every panel), read from the rows of the rack that owns them.
    let mut inventory = Vec::new();
    let mut found_panels = Vec::new();
    for (name, panel) in &panel_chains {
        let mut kinds = Vec::new();
        for depth in 1..=panel.len() {
            kinds.push(src.kind(ex.term_of(&panel[..depth]))?);
        }
        kinds.pop();
        let enclosed = kinds
            .iter()
            .rev()
            .find_map(|k| match k {
                Some(ComponentKind::Rack) => Some(false),
                Some(k) if k.is_device() => Some(true),
                _ => None,
            })
            .unwrap_or(false);
        if enclosed {
            continue;
        }
        found_panels.push(Placed {
            path: name.clone(),
            chain: panel.clone(),
        });
        // The row of the panel lies in the term of an enclosing placement: the deepest first.
        'owners: for depth in (0..panel.len()).rev() {
            let owner = &panel[..depth];
            let term = ex.term_of(owner);
            let base = render_chain(src, root, owner);
            for (_, value) in src.model.rows_of(term, Table::Panels) {
                let def: fabric_model::PatchPanelDef =
                    serde_json::from_value(absolutize(value.clone(), &base))?;
                if def.id == *name {
                    inventory.push(def);
                    break 'owners;
                }
            }
        }
    }
    let found = Found {
        cables: cables.into_values().collect(),
        panels: found_panels,
        panel_paths: panel_chains.keys().cloned().collect(),
        parts: Vec::new(),
        internal_contacts: Vec::new(),
    };
    let routes = build_routes(src.model, &ex, found, true)?;
    Ok(HarnessUnit {
        routes,
        panels: inventory,
    })
}

// ---------------------------------------------------------------------------------------------
// The sources agree

/// What [`check_sources_agree`] compared.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SourceCounts {
    pub cables: usize,
    pub ends: usize,
}

/// The two sources of net resolution, the `BuildCx` facts and the rows of `model`, give the same
/// ends for every lane end of every cable placement (cheap, and it catches a loss in the rows
/// directly): `net_ends` from the cable terminal over both, equal as values.
pub fn check_sources_agree(cx: &BuildCx<'_>, model: &Model) -> Result<SourceCounts> {
    let src = ModelSource::new(model, cx);
    let root = cx.root();
    let cables = placements(&src, root)?.cables;
    let mut counts = SourceCounts::default();
    // Every cable is checked on its own and reads only shared state: they run in parallel, and the
    // verdicts are read in cable order, so the first failure is the same as in a serial loop.
    use rayon::prelude::*;
    let verdicts: Vec<Result<usize>> = cables
        .par_iter()
        .map(|placed| -> Result<usize> {
            let cable_term = {
                let terms = terms_along(cx, root, &placed.chain);
                *terms.last().expect("a cable")
            };
            let data = src.data(cable_term)?;
            let ty = data.cable.as_ref().context("a cable type row")?;
            let mut ends = 0;
            for end in &ty.ends {
                for pin in &end.pins {
                    let start = Pinned {
                        chain: placed.chain.clone(),
                        pin: LocalPin(*pin),
                    };
                    let facts = wiring::net_ends(cx, root, &start)?;
                    let rows = wiring::net_ends(&src, root, &start)?;
                    ensure!(
                        facts == rows,
                        "cable {} terminal {}: the facts give {facts:?}, the rows give {rows:?}",
                        placed.path,
                        ty.terminals[*pin as usize]
                    );
                    ensure!(
                        cx.terminal_id(cable_term, LocalPin(*pin))?
                            == src.terminal_id(cable_term, LocalPin(*pin))?,
                        "cable {} terminal {pin}: the terminal ids differ",
                        placed.path
                    );
                    ends += 1;
                }
            }
            Ok(ends)
        })
        .collect();
    for verdict in verdicts {
        counts.ends += verdict?;
        counts.cables += 1;
    }
    // The decoded nets equal the facts of every term.
    for term in cx.ids().keys() {
        let (a, b) = (cx.pins(term)?, src.pins(term)?);
        let which = [
            ("nets", a.nets == b.nets),
            ("stubs", a.stubs == b.stubs),
            ("pin_runs", a.pin_runs == b.pin_runs),
            ("up_runs", a.up_runs == b.up_runs),
            ("reach", a.reach == b.reach),
        ]
        .into_iter()
        .filter(|(_, same)| !same)
        .map(|(name, _)| name)
        .collect::<Vec<_>>();
        ensure!(
            which.is_empty(),
            "term {}: the decoded {which:?} differ from the facts",
            cx.ids().name(term)
        );
        let data = src.data(term)?;
        if let Some(cable) = &data.cable {
            for pin in 0..cable.terminals.len() as u32 {
                ensure!(
                    cx.cable_partner(term, LocalPin(pin))?
                        == src.cable_partner(term, LocalPin(pin))?,
                    "term {}: the lane continuity of terminal {pin} differs",
                    cx.ids().name(term)
                );
            }
        }
        if let Some(passive) = &data.passive {
            for pin in passive.front.iter().chain(&passive.back) {
                ensure!(
                    cx.panel_across(term, LocalPin(*pin))?
                        == src.panel_across(term, LocalPin(*pin))?,
                    "term {}: the panel continuity of terminal {pin} differs",
                    cx.ids().name(term)
                );
            }
        }
        ensure!(
            *cx.exports(term)? == *src.exports(term)? && cx.kind(term)? == src.kind(term)?,
            "term {}: the decoded exports or kind differ from the facts",
            cx.ids().name(term)
        );
    }
    Ok(counts)
}

/// The route tables of the lane paths that start at `starts`, composed lazily (RT-ARCH-1036): each
/// lane path ([`wiring::lane_path`]) names the cables it runs and the panels it crosses, and the
/// tables of just those are built by the code of [`expand_routes`] (the segments of lanes that
/// leave the listing are dropped, as for a unit). The cost is the cables on the lane paths, never
/// the placements of the design.
pub(crate) fn routes_from(
    src: &ModelSource<'_>,
    starts: &[wiring::Pinned],
) -> Result<(Routes, BTreeSet<String>)> {
    let root = src.structure.root();
    let ex = Expander { src, root };
    let mut cables: BTreeMap<String, Placed> = BTreeMap::new();
    let mut panels: BTreeMap<String, Placed> = BTreeMap::new();
    for start in starts {
        let Some(path) = wiring::lane_path(src, start)? else {
            continue;
        };
        for step in &path.steps {
            let (chain, into) = match step {
                wiring::Step::Segment { cable, .. } => (cable, &mut cables),
                wiring::Step::Crossing { panel, .. } => (panel, &mut panels),
            };
            let path = render_chain(src, root, chain);
            into.entry(path.clone()).or_insert(Placed {
                path,
                chain: chain.clone(),
            });
        }
    }
    let panel_paths: BTreeSet<_> = panels.keys().cloned().collect();
    let found = Found {
        cables: cables.into_values().collect(),
        panel_paths: panel_paths.clone(),
        panels: panels.into_values().collect(),
        parts: Vec::new(),
        internal_contacts: Vec::new(),
    };
    Ok((build_routes(src.model, &ex, found, true)?, panel_paths))
}

/// Prove each saved straight cable has the exact net ends used by the lazy
/// lane reader, once per owning term. The path fold independently handles
/// composition through those exits and checks every placed lane closes.
pub fn prove_packet_cable_rows(stored: &crate::model_store::StoredModel) -> Result<Option<usize>> {
    prove_cable_rows(stored, false)
}

/// Verify the local cable contact rows. For mapped cables and assemblies
/// the caller must separately hold their bound manufacturing types and
/// assembly mating; this fold checks only the stored wire contacts.
pub(super) fn prove_cable_rows(
    stored: &crate::model_store::StoredModel,
    checked_types: bool,
) -> Result<Option<usize>> {
    let model = &stored.model;
    let source = ModelSource::new(model, model);
    let mut covered = 0usize;
    for (&term, &copies) in &model.placement_counts {
        if copies == 0 {
            continue;
        }
        for (index, cell) in model.cells_of(term).iter().enumerate() {
            let Some(ty) = source.data(cell.child)?.cable.clone() else {
                if source.kind(cell.child)? == Some(ComponentKind::Cable) {
                    return Ok(None);
                }
                continue;
            };
            if source.kind(cell.child)? != Some(ComponentKind::Cable)
                || (!checked_types && (ty.harness.is_some() || ty.binary_map.is_some()))
                || ty.length_nm.is_none()
            {
                return Ok(None);
            }
            let index = u32::try_from(index)?;
            let row = source.cable_row(term, LocalCell(index), &cell.name)?;
            if row.cell != index
                || row.cable_type != model.terms[&cell.child].label
                || row.ends.len() != ty.ends.len()
            {
                return Ok(None);
            }
            for (pins, lanes) in ty.ends.iter().zip(&row.ends) {
                if pins.pins.len() != lanes.len() {
                    return Ok(None);
                }
                for (&pin, row) in pins.pins.iter().zip(lanes) {
                    let (mut peers, exits) =
                        wiring::local_end_parts(&source, term, LocalCell(index), LocalPin(pin))?;
                    if exits != row.exits
                        || peers.len() > 1
                        || (peers.is_empty() && exits.is_empty())
                    {
                        return Ok(None);
                    }
                    let terminal = match peers.pop() {
                        Some(peer) => {
                            let Some(outer) = peer.outer else {
                                return Ok(None);
                            };
                            Some((
                                outer.chain.into_iter().map(|cell| cell.0).collect(),
                                outer.pin.0,
                            ))
                        }
                        None => None,
                    };
                    if terminal != row.terminal {
                        return Ok(None);
                    }
                }
            }
            covered += 1;
        }
    }
    let stored_rows = model
        .rows
        .keys()
        .filter(|key| key.table == Table::Cables)
        .count();
    Ok((covered == stored_rows).then_some(covered))
}

/// The connections that end on the terminals `starts` (the ports of observed links), composed
/// lazily by [`routes_from`]. A terminal no cable ends on gives no connection.
pub fn terminal_connections(
    src: &ModelSource<'_>,
    starts: &[wiring::Pinned],
) -> Result<Vec<ConnectionDef>> {
    let root = src.structure.root();
    let mut ports = BTreeSet::new();
    for start in starts {
        ports.insert(render_terminal(src, root, start)?);
    }
    let mut connections = routes_from(src, starts)?.0.connections;
    connections.retain(|c| ports.contains(&c.src_path) || ports.contains(&c.dst_path));
    Ok(connections)
}

/// Prove this terminal has the same absent cable continuation in every
/// placement of a scope. Its whole starting net stays within the scope.
pub(crate) fn closed_noncable_terminal(
    source: &ModelSource<'_>,
    scope: TermKey,
    terminal: &wiring::Pinned,
) -> Result<bool> {
    if !wiring::terminal_net_closes_in(source, scope, &terminal.chain, terminal.pin)? {
        return Ok(false);
    }
    let Some(ends) = wiring::net_ends(source, scope, terminal)? else {
        return Ok(false);
    };
    if ends.iter().any(|end| end.kind == ComponentKind::Cable) {
        return Ok(false);
    }
    // The preserved lane walker also checks malformed multi-ended nets.
    Ok(wiring::lane_path_from(source, scope, terminal)?.is_none())
}

/// The fabric links that end on the named terminals.
pub(crate) fn terminal_fabric_links(
    src: &ModelSource<'_>,
    starts: &[Pinned],
) -> Result<Vec<InternalFabricLink>> {
    let root = src.structure.root();
    let ports = starts
        .iter()
        .map(|start| render_terminal(src, root, start))
        .collect::<Result<BTreeSet<_>>>()?;
    let mut links = routes_from(src, starts)?.0.fabric_links;
    links.retain(|link| ports.contains(&link.from_port) || ports.contains(&link.to_port));
    Ok(links)
}

/// The two actual terminal landings of a scalar cable placed directly by the
/// root. A parent plane can use these pins as an edge between branch summaries.
pub(crate) fn scalar_parent_landings(
    src: &ModelSource<'_>,
    cable: &[LocalCell],
    path: &str,
) -> Result<Option<[wiring::Pinned; 2]>> {
    let child = *terms_along(src, src.root(), cable)
        .last()
        .context("a placed cable")?;
    let data = src.data(child)?;
    let Some(ty) = &data.cable else {
        return Ok(None);
    };
    if ty.harness.is_some()
        || ty.ends.len() != 2
        || ty.ends.iter().any(|end| end.pins.len() != 1)
        || ty.lane_map.as_slice() != [0]
    {
        return Ok(None);
    }
    Ok(cable_route_starts(src, cable, path)?.try_into().ok())
}

/// The connections whose route runs through the cable, in flat order.
pub fn cable_connections(src: &ModelSource<'_>, cable: &[LocalCell]) -> Result<Vec<ConnectionDef>> {
    Ok(cable_connections_and_panels(src, cable)?.0)
}

/// The complete connections and the authored panel placements on the cable's lane paths.
pub(crate) fn cable_connections_and_panels(
    src: &ModelSource<'_>,
    cable: &[LocalCell],
) -> Result<(Vec<ConnectionDef>, BTreeSet<String>)> {
    let path = render_chain(src, src.root(), cable);
    let (mut routes, panels) = routes_through_cable(src, cable, &path)?;
    routes
        .connections
        .retain(|connection| connection.segment_cable_ids.contains(&path));
    Ok((routes.connections, panels))
}

/// The fabric links whose route runs through the cable.
pub(crate) fn cable_fabric_links(
    src: &ModelSource<'_>,
    cable: &[LocalCell],
    path: &str,
) -> Result<Vec<InternalFabricLink>> {
    let mut links = routes_through_cable(src, cable, path)?.0.fabric_links;
    links.retain(|link| link.segment_cable_ids.iter().any(|id| id == path));
    Ok(links)
}

/// Compose the lane paths in both directions from each end of the named cable.
pub(crate) fn routes_through_cable(
    src: &ModelSource<'_>,
    cable: &[LocalCell],
    path: &str,
) -> Result<(Routes, BTreeSet<String>)> {
    routes_from(src, &cable_route_starts(src, cable, path)?)
}

/// The lane terminals that the named cable can reach at its physical ends.
pub(crate) fn cable_route_starts(
    src: &ModelSource<'_>,
    cable: &[LocalCell],
    path: &str,
) -> Result<Vec<wiring::Pinned>> {
    let root = src.structure.root();
    let ex = Expander { src, root };
    let (cell, parent) = (
        *cable.last().context("a cable cell")?,
        &cable[..cable.len() - 1],
    );
    let parent_term = ex.term_of(parent);
    let cable_term = src.child(parent_term, cell);
    let ty = src
        .data(cable_term)?
        .cable
        .clone()
        .with_context(|| format!("cable {path} has no CableTypes row"))?;
    let row = src.cable_row(parent_term, cell, path)?;
    let mut starts = Vec::new();
    for (end_type, ends) in ty.ends.iter().zip(&row.ends) {
        for (pin, end) in end_type.pins.iter().zip(ends) {
            let terminal = &ty.terminals[*pin as usize];
            if let Some(resolved) = ex.resolve(path, cable, terminal, end, ty.harness.is_some())? {
                starts.push(resolved.outer);
            }
        }
    }
    Ok(starts)
}

// ---------------------------------------------------------------------------------------------
// The cable placements, one at a time (RT-ARCH-1030)

/// One end of a placed cable: the device or panel the cable's first lane mates and the face it
/// mates there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CableEnd {
    /// The flat path of the owner (a device or a panel).
    pub owner: String,
    /// The cells from the root to the owner.
    pub owner_chain: Vec<LocalCell>,
    /// The port or face the end is bound to (`ConnectorDef::bind_port`).
    pub port: String,
    /// Whether the owner is a patch panel (the connector is a panel face).
    pub panel: bool,
    /// The flat path of the nearest rack at or above the owner, if a rack carries it.
    pub rack: Option<String>,
}

/// A cable placement and the rows of it alone: what [`expand_routes`] makes of that cable, with
/// the owner each end mates.
#[derive(Debug, Clone)]
pub struct CablePlacement {
    /// The flat path of the cable.
    pub path: String,
    /// The cells from the root to the cable.
    pub chain: Vec<LocalCell>,
    /// The two connector rows of this one cable, end `a` then end `b`.
    pub connectors: [ConnectorDef; 2],
    pub ends: [CableEnd; 2],
    /// What the cable's type states once: strands, medium, authored length and its unknown reason.
    pub cable_type: Arc<CableTypeRow>,
}

/// Visit every plain cable placement of the model in cell order, depth first, with the rows of
/// that cable alone. Nothing is listed: the walk holds one cable's rows at a time. A harness cable
/// is refused until its legs compose (RT-ARCH-1030).
pub fn for_each_cable_placement(
    model: &Model,
    visit: &mut dyn FnMut(CablePlacement) -> Result<()>,
) -> Result<()> {
    let src = ModelSource::new(model, model);
    let root = src.structure.root();
    let ex = Expander { src: &src, root };
    let mut chain = Vec::new();
    let mut order = HashMap::new();
    let mut last: Option<String> = None;
    walk_cables(&ex, model, root, &mut chain, &mut order, &mut last, visit)
}

/// The cells of `term` in natural path order of their spelling (RT-ARCH-1035), computed once.
fn cells_in_natural_order<'o>(
    src: &ModelSource<'_>,
    order: &'o mut HashMap<TermKey, Vec<u32>>,
    term: TermKey,
) -> &'o [u32] {
    order.entry(term).or_insert_with(|| {
        let mut cells: Vec<(String, u32)> = (0..src.structure.cell_count(term) as u32)
            .map(|index| (src.render_cell(term, LocalCell(index)), index))
            .collect();
        cells.sort_by(|a, b| fabric_model::path_order::compare_paths(&a.0, &b.0));
        cells.into_iter().map(|(_, index)| index).collect()
    })
}

/// The cable at `path` follows the one before it in natural path order: a walk that visits the
/// cells of each term in natural order, parent first, makes that order by construction, so this
/// is a check of the walk (debug builds and the law tests), never a refusal of a design.
fn check_natural_order(last: &mut Option<String>, path: &str) {
    if let Some(before) = last.as_deref() {
        debug_assert!(
            fabric_model::path_order::compare_paths(before, path).is_lt(),
            "cable {path} follows {before} in the walk but not in natural path order"
        );
    }
    *last = Some(path.to_owned());
}

fn walk_cables(
    ex: &Expander<'_>,
    model: &Model,
    term: TermKey,
    chain: &mut Vec<LocalCell>,
    order: &mut HashMap<TermKey, Vec<u32>>,
    last: &mut Option<String>,
    visit: &mut dyn FnMut(CablePlacement) -> Result<()>,
) -> Result<()> {
    let src = ex.src;
    let cells: Vec<u32> = cells_in_natural_order(src, order, term).to_vec();
    for index in cells {
        let cell = LocalCell(index);
        let child = src.child(term, cell);
        chain.push(cell);
        if src.kind(child)? == Some(ComponentKind::Cable) && !is_harness_cell(src, child)? {
            let placement = resolve_cable(ex, term, cell, child, chain)?;
            check_natural_order(last, &placement.path);
            visit(placement)?;
        }
        if src.structure.cell_count(child) > 0 {
            walk_cables(ex, model, child, chain, order, last, visit)?;
        }
        chain.pop();
    }
    Ok(())
}

/// The placement of the plain cable at `chain` (a cable cell of `term`, whose child term is
/// `child`): the same lane ends and faces [`expand_plain`] resolves, checked in its words, and the
/// two connector rows it makes. The work is the cable's own: its lanes and the nets above it, never
/// the model's.
fn resolve_cable(
    ex: &Expander<'_>,
    term: TermKey,
    cell: LocalCell,
    child: TermKey,
    chain: &[LocalCell],
) -> Result<CablePlacement> {
    let src = ex.src;
    let path = render_chain(src, ex.root, chain);
    let ty = src
        .data(child)?
        .cable
        .clone()
        .with_context(|| format!("cable {path} has no CableTypes row"))?;
    ensure!(
        ty.harness.is_none(),
        "cable {path} is a harness: harness legs are not yet streamed (RT-ARCH-1030)"
    );
    let row = src.cable_row(term, cell, &path)?;
    ensure!(
        row.ends.len() == ty.ends.len(),
        "cable {path}: {} ends in its row, {} in its type",
        row.ends.len(),
        ty.ends.len()
    );
    let lanes = ty.ends[0].pins.len();
    let mut ends = Vec::new();
    let mut connectors = Vec::new();
    for (end_type, lane_ends) in ty.ends.iter().zip(&row.ends) {
        let mut face: Option<String> = None;
        let mut owner: Option<(String, Vec<LocalCell>, bool)> = None;
        for (lane, (pin, end)) in end_type.pins.iter().zip(lane_ends).enumerate() {
            let terminal = &ty.terminals[*pin as usize];
            let resolved = ex
                .resolve(&path, chain, terminal, end, false)?
                .expect("a plain cable end has exactly one peer");
            let at = ex.face_of(&resolved)?;
            let bind = match &at.row.face {
                Some(id) => {
                    ensure!(
                        at.row.lanes == Some(lanes as u32) && at.row.lane == Some(lane as u32),
                        "{}",
                        crate::verilog_cable_rows::lane_face_message(
                            &path,
                            lane,
                            &at.owner,
                            &at.terminal
                        )
                    );
                    format!("{}/{}", at.owner, escape(id))
                }
                None => {
                    ensure!(
                        lanes == 1,
                        "{}",
                        crate::verilog_cable_rows::whole_face_message(
                            &path,
                            &at.owner,
                            &at.terminal
                        )
                    );
                    resolved.port.clone()
                }
            };
            ensure!(
                face.get_or_insert_with(|| bind.clone()) == &bind,
                "{}",
                crate::verilog_cable_rows::spans_faces_message(&path)
            );
            if owner.is_none() {
                let owner_chain = if resolved.device {
                    resolved.outer.chain.clone()
                } else {
                    resolved.leaf.chain.clone()
                };
                owner = Some((at.owner, owner_chain, resolved.device));
            }
        }
        let face = face.context("cable end has no lanes")?;
        let (owner, owner_chain, _) = owner.context("cable end has no lanes")?;
        let panel = src.kind(ex.term_of(&owner_chain))? == Some(ComponentKind::Panel);
        let rack = nearest_rack(ex, &owner_chain)?;
        connectors.push(crate::verilog_cable_rows::connector_row(
            &path,
            &end_type.name,
            &end_type.connector,
            &face,
            ty.length_nm,
            ty.part.clone(),
            ty.medium,
        ));
        ends.push(CableEnd {
            owner,
            owner_chain,
            port: face,
            panel,
            rack,
        });
    }
    let ends: [CableEnd; 2] = ends
        .try_into()
        .map_err(|_| anyhow::anyhow!("cable {path} does not have two ends"))?;
    let connectors: [ConnectorDef; 2] = connectors
        .try_into()
        .map_err(|_| anyhow::anyhow!("cable {path} does not have two ends"))?;
    Ok(CablePlacement {
        path,
        chain: chain.to_vec(),
        connectors,
        ends,
        cable_type: ty,
    })
}

/// The placement of the plain cable at `chain`, resolved alone.
pub fn cable_placement_at(model: &Model, chain: &[LocalCell]) -> Result<CablePlacement> {
    let src = ModelSource::new(model, model);
    let ex = Expander {
        src: &src,
        root: src.structure.root(),
    };
    let (&cell, above) = chain.split_last().context("a cable has a cell")?;
    let term = ex.term_of(above);
    let child = src.child(term, cell);
    resolve_cable(&ex, term, cell, child, chain)
}

/// Visit the first cable cell of every cable type, in cell order: its cells from the root and its
/// type, resolving nothing.
pub fn for_each_cable_type_first_cell(
    model: &Model,
    visit: &mut dyn FnMut(&[LocalCell], &CableTypeRow) -> Result<()>,
) -> Result<()> {
    fn walk(
        src: &ModelSource<'_>,
        term: TermKey,
        chain: &mut Vec<LocalCell>,
        seen: &mut BTreeSet<TermKey>,
        done: &mut BTreeSet<TermKey>,
        visit: &mut dyn FnMut(&[LocalCell], &CableTypeRow) -> Result<()>,
    ) -> Result<()> {
        for index in 0..src.structure.cell_count(term) {
            let cell = LocalCell(index as u32);
            let child = src.child(term, cell);
            chain.push(cell);
            if src.kind(child)? == Some(ComponentKind::Cable) {
                if !is_harness_cell(src, child)? && seen.insert(child) {
                    let ty = src
                        .data(child)?
                        .cable
                        .clone()
                        .context("a cable cell has no CableTypes row")?;
                    visit(chain, &ty)?;
                }
            } else if src.structure.cell_count(child) > 0 && done.insert(child) {
                // The first cable cell of a type below a term is the first below any placement
                // of that term, so each term is entered once.
                walk(src, child, chain, seen, done, visit)?;
            }
            chain.pop();
        }
        Ok(())
    }
    let src = ModelSource::new(model, model);
    let root = src.structure.root();
    walk(
        &src,
        root,
        &mut Vec::new(),
        &mut BTreeSet::new(),
        &mut BTreeSet::new(),
        visit,
    )
}

/// The flat path of the nearest rack at or above the part at `chain`, if any.
fn nearest_rack(ex: &Expander<'_>, chain: &[LocalCell]) -> Result<Option<String>> {
    let mut term = ex.root;
    let mut racks = Vec::new();
    for (depth, cell) in chain.iter().enumerate() {
        term = ex.src.child(term, *cell);
        let rack_row = ex
            .src
            .model
            .rows
            .range(
                RowKey {
                    term,
                    table: Table::Racks,
                    key: String::new(),
                }..,
            )
            .next()
            .is_some_and(|(key, _)| key.term == term && key.table == Table::Racks);
        if rack_row || ex.src.kind(term)? == Some(ComponentKind::Rack) {
            racks.push(depth + 1);
        }
    }
    Ok(racks
        .last()
        .map(|depth| render_chain(ex.src, ex.root, &chain[..*depth])))
}

/// Whether the cable cell whose term is `child` is a harness.
pub(crate) fn is_harness_cell(src: &ModelSource<'_>, child: TermKey) -> Result<bool> {
    Ok(src
        .data(child)?
        .cable
        .as_ref()
        .is_some_and(|ty| ty.harness.is_some()))
}

/// Visit the flat path of every cable placement in cell order, depth first, resolving nothing;
/// the flag says whether the cable is a harness (an assembly, not a plain cable).
pub fn for_each_cable_path(
    model: &Model,
    visit: &mut dyn FnMut(&str, bool) -> Result<()>,
) -> Result<()> {
    visit_cable_paths(model, &mut |path, ty| {
        visit(path, ty.is_some_and(|ty| ty.harness.is_some()))
    })
}

/// Visit the path and authored type of each plain cable without resolving its terminations.
pub fn for_each_plain_cable_identity(
    model: &Model,
    visit: &mut dyn FnMut(&str, &CableTypeRow) -> Result<()>,
) -> Result<()> {
    visit_cable_paths(model, &mut |path, ty| {
        let ty = ty.with_context(|| format!("cable {path} has no CableTypes row"))?;
        if ty.harness.is_none() {
            visit(path, ty)?;
        }
        Ok(())
    })
}

fn visit_cable_paths(
    model: &Model,
    visit: &mut dyn FnMut(&str, Option<&CableTypeRow>) -> Result<()>,
) -> Result<()> {
    fn walk(
        src: &ModelSource<'_>,
        root: TermKey,
        term: TermKey,
        chain: &mut Vec<LocalCell>,
        order: &mut HashMap<TermKey, Vec<u32>>,
        visit: &mut dyn FnMut(&str, Option<&CableTypeRow>) -> Result<()>,
    ) -> Result<()> {
        let cells: Vec<u32> = cells_in_natural_order(src, order, term).to_vec();
        for index in cells {
            let cell = LocalCell(index);
            let child = src.child(term, cell);
            chain.push(cell);
            if src.kind(child)? == Some(ComponentKind::Cable) {
                let ty = &src.data(child)?.cable;
                visit(&render_chain(src, root, chain), ty.as_deref())?;
            }
            if src.structure.cell_count(child) > 0 {
                walk(src, root, child, chain, order, visit)?;
            }
            chain.pop();
        }
        Ok(())
    }
    let src = ModelSource::new(model, model);
    let root = src.structure.root();
    walk(
        &src,
        root,
        root,
        &mut Vec::new(),
        &mut HashMap::new(),
        visit,
    )
}

/// The route rows of ONE cable placement (RT-ARCH-1040, the target session's per-cable record):
/// what [`expand_routes`] derives for that cable alone, over a source the caller keeps (so the
/// terms decoded for one cable serve the next). `chain` is the cells from the root to the cable
/// cell, `path` its rendered path, `panel_paths` the placed panels' paths a harness leg hands
/// over at (empty for a plain cable).
pub fn placed_cable_routes(
    src: &ModelSource<'_>,
    chain: &[LocalCell],
    path: &str,
    panel_paths: &BTreeSet<String>,
) -> Result<Routes> {
    let root = src.structure.root();
    let ex = Expander { src, root };
    let placed = Placed {
        path: path.to_owned(),
        chain: chain.to_vec(),
    };
    let (cell, parent) = (
        *chain.last().context("a cable placement has a cell")?,
        &chain[..chain.len() - 1],
    );
    let parent_term = ex.term_of(parent);
    let cable_term = src.child(parent_term, cell);
    let ty = src
        .data(cable_term)?
        .cable
        .clone()
        .with_context(|| format!("cable {path} has no CableTypes row"))?;
    let row = src.cable_row(parent_term, cell, path)?;
    ensure!(
        row.ends.len() == ty.ends.len(),
        "cable {path}: {} ends in its row, {} in its type",
        row.ends.len(),
        ty.ends.len()
    );
    let mut routes = Routes {
        connections: Vec::new(),
        connectors: Vec::new(),
        cable_assemblies: Vec::new(),
        end_faces: Vec::new(),
        binary_cable_position_maps: BTreeMap::new(),
        fabric_links: Vec::new(),
        terminal_ends: BTreeSet::new(),
    };
    match &ty.harness {
        Some(harness) => expand_harness(
            &ex,
            &mut routes,
            panel_paths,
            path,
            &placed,
            &ty,
            harness,
            &row,
            RouteTables::Full,
        )?,
        None => expand_plain(
            &ex,
            &mut routes,
            path,
            &placed,
            &ty,
            &row,
            RouteTables::Full,
        )?,
    }
    Ok(routes)
}

/// Visit every harness cable placement in cell order, depth first: its flat path, its cells from
/// the root and its type, resolving nothing.
pub fn for_each_harness_cell(
    model: &Model,
    visit: &mut dyn FnMut(&str, &[LocalCell], &CableTypeRow) -> Result<()>,
) -> Result<()> {
    fn walk(
        src: &ModelSource<'_>,
        root: TermKey,
        term: TermKey,
        chain: &mut Vec<LocalCell>,
        order: &mut HashMap<TermKey, Vec<u32>>,
        visit: &mut dyn FnMut(&str, &[LocalCell], &CableTypeRow) -> Result<()>,
    ) -> Result<()> {
        let cells: Vec<u32> = cells_in_natural_order(src, order, term).to_vec();
        for index in cells {
            let cell = LocalCell(index);
            let child = src.child(term, cell);
            chain.push(cell);
            if src.kind(child)? == Some(ComponentKind::Cable) {
                let ty = src
                    .data(child)?
                    .cable
                    .clone()
                    .context("a cable cell has no CableTypes row")?;
                if ty.harness.is_some() {
                    visit(&render_chain(src, root, chain), chain, &ty)?;
                }
            }
            if src.structure.cell_count(child) > 0 {
                walk(src, root, child, chain, order, visit)?;
            }
            chain.pop();
        }
        Ok(())
    }
    let src = ModelSource::new(model, model);
    let root = src.structure.root();
    walk(
        &src,
        root,
        root,
        &mut Vec::new(),
        &mut HashMap::new(),
        visit,
    )
}

// ---------------------------------------------------------------------------------------------
// The wires of the panels, read one terminal at a time (RT-ARCH-1030)

/// The far end of a cable seen from one of its terminals: the owner and port there, and the cable.
#[derive(Debug, Clone, PartialEq)]
pub struct FarEnd {
    pub owner: String,
    pub port: String,
    /// The flat path of the cable.
    pub cable: String,
    /// The end of the cable the terminal is on: 0 is end `a`, 1 end `b`.
    pub near_end: usize,
    /// The cable's authored length in metres, and the reason it is unknown.
    pub length_m: Option<f64>,
    pub length_unknown: Option<String>,
}

/// The panels of the stored model asked what their terminals are cabled to: the far end of the
/// cable on a panel terminal is resolved from that cable's own lanes and the nets above it, never
/// from a listing of the cables.
pub struct PanelWires<'a> {
    src: ModelSource<'a>,
    root: TermKey,
    cell_names: Vec<OnceLock<HashMap<&'a str, LocalCell>>>,
}

impl<'a> PanelWires<'a> {
    pub fn new(model: &'a Model) -> Self {
        Self::at_term(model, model.root)
    }

    pub(crate) fn at_term(model: &'a Model, root: TermKey) -> Self {
        let src = ModelSource::new(model, model);
        let cell_names = (0..src.terms.0.len()).map(|_| OnceLock::new()).collect();
        Self {
            src,
            root,
            cell_names,
        }
    }

    /// Resolve the longest whole cell name, including generate scope
    /// components. Only terms on requested paths build a borrowed index.
    fn cell_prefix<'p>(
        &self,
        term: TermKey,
        path: &'p str,
        allow_whole: bool,
    ) -> Option<(LocalCell, &'p str)> {
        let model = self.src.model;
        let base = model.terms.get(&term)?.variant_of.unwrap_or(term);
        let names = self.cell_names.get(base.0 as usize)?.get_or_init(|| {
            model
                .cells_of(base)
                .iter()
                .enumerate()
                .map(|(index, cell)| (cell.name.as_str(), LocalCell(index as u32)))
                .collect()
        });
        if allow_whole {
            if let Some(&cell) = names.get(path) {
                return Some((cell, ""));
            }
        }
        path.match_indices('/').rev().find_map(|(split, _)| {
            names
                .get(&path[..split])
                .map(|&cell| (cell, &path[split + 1..]))
        })
    }

    /// The cells that spell `relative`, a path below the part at `from` (the cells from the root):
    /// at each step the cell with the longest name that begins what is left. `None` when a step
    /// matches no cell.
    pub fn chain_of(&self, from: &[LocalCell], relative: &str) -> Option<Vec<LocalCell>> {
        let ex = Expander {
            src: &self.src,
            root: self.root,
        };
        let mut chain = from.to_vec();
        let mut term = ex.term_of(from);
        let mut rest = relative.trim_start_matches('/');
        while !rest.is_empty() {
            let (cell, tail) = self.cell_prefix(term, rest, true)?;
            term = self.src.child(term, cell);
            chain.push(cell);
            rest = tail.trim_start_matches('/');
        }
        Some(chain)
    }

    /// Resolve the bound port of an assembly to its owning cell, panel identity and enclosing rack.
    pub fn assembly_end(&self, port: &str) -> Result<CableEnd> {
        let (owner, _) = port
            .rsplit_once('/')
            .with_context(|| format!("assembly port {port} has no owning cell"))?;
        let owner_chain = self
            .chain_of(&[], owner)
            .with_context(|| format!("assembly port {port} belongs to an unknown cell"))?;
        let ex = Expander {
            src: &self.src,
            root: self.root,
        };
        Ok(CableEnd {
            panel: self.src.kind(ex.term_of(&owner_chain))? == Some(ComponentKind::Panel),
            rack: nearest_rack(&ex, &owner_chain)?,
            owner: owner.to_owned(),
            owner_chain,
            port: port.to_owned(),
        })
    }

    /// A named harness and its physical legs, resolved only within that assembly's route unit.
    pub fn assembly_at_path(
        &self,
        path: &str,
    ) -> Result<Option<(CableAssemblyDef, Vec<AssemblyLeg>)>> {
        let Some(chain) = self.chain_of(&[], path) else {
            return Ok(None);
        };
        let ex = Expander {
            src: &self.src,
            root: self.root,
        };
        let data = self.src.data(ex.term_of(&chain))?;
        let Some(harness) = data.cable.as_ref().and_then(|cable| cable.harness.as_ref()) else {
            return Ok(None);
        };
        let assembly = harness_unit(&self.src, &chain)?
            .routes
            .cable_assemblies
            .into_iter()
            .find(|assembly| assembly.id == path)
            .with_context(|| format!("the harness at {path} has no placed assembly"))?;
        let legs = harness.legs.iter().map(|leg| leg.at(path)).collect();
        Ok(Some((assembly, legs)))
    }

    /// The cells and the terminal that a port path names: the longest run of cells the path
    /// begins with, then the terminal's pin by its (escaped) name in the last cell's term.
    pub fn port_terminal(&self, port: &str) -> Result<Option<(Vec<LocalCell>, u32)>> {
        let mut chain = Vec::new();
        let mut term = self.root;
        let mut rest = port;
        while let Some((cell, tail)) = self.cell_prefix(term, rest, false) {
            term = self.src.child(term, cell);
            chain.push(cell);
            rest = tail;
        }
        let data = self.src.data(term)?;
        Ok(data
            .terminal_ids
            .iter()
            .position(|id| !id.is_empty() && escape(id) == rest)
            .map(|pin| (chain, pin as u32)))
    }

    /// The pin of lane 0 of the face `face` of the part at `chain`, or of the terminal named
    /// `face` when it has no lanes.
    pub fn face_pin(&self, chain: &[LocalCell], face: &str) -> Result<Option<u32>> {
        let ex = Expander {
            src: &self.src,
            root: self.root,
        };
        let data = self.src.data(ex.term_of(chain))?;
        Ok(data
            .faces
            .values()
            .find(|row| row.face.as_deref() == Some(face) && row.lane.unwrap_or(0) == 0)
            .map(|row| row.pin)
            .or_else(|| data.faces.get(face).map(|row| row.pin)))
    }

    /// The owner and port at the far end of the cable on the terminal `pin` of the part at
    /// `chain`; `None` when no cable ends there.
    pub fn far_end(&self, chain: &[LocalCell], pin: u32) -> Result<Option<FarEnd>> {
        let ex = Expander {
            src: &self.src,
            root: self.root,
        };
        let start = Pinned {
            chain: chain.to_vec(),
            pin: LocalPin(pin),
        };
        let Some(attached) = super::wiring::net_ends(&self.src, self.root, &start)? else {
            return Ok(None);
        };
        for end in attached {
            if end.kind != ComponentKind::Cable {
                continue;
            }
            let (cell, above) = end
                .leaf
                .chain
                .split_last()
                .context("a cable end names no cell")?;
            let term = ex.term_of(above);
            let child = self.src.child(term, *cell);
            let ty = self
                .src
                .data(child)?
                .cable
                .clone()
                .context("a cable has no type row")?;
            // Face sheets model the peer of a two-connector mate. The branches of a
            // harness are listed by its assembly and leg schedules instead.
            if ty.harness.is_some() {
                continue;
            }
            let at = ty
                .ends
                .iter()
                .position(|end_type| end_type.pins.contains(&end.leaf.pin.0))
                .context("a cable terminal is on no end of its type")?;
            let placement = resolve_cable(&ex, term, *cell, child, &end.leaf.chain)?;
            let far = &placement.ends[1 - at];
            return Ok(Some(FarEnd {
                owner: far.owner.clone(),
                port: far.port.clone(),
                cable: placement.path.clone(),
                near_end: at,
                length_m: placement.connectors[0].length_m,
                length_unknown: placement.cable_type.length_unknown.clone(),
            }));
        }
        Ok(None)
    }
}

// ---------------------------------------------------------------------------------------------
// What a cable and a closed link carry (RT-ARCH-1030, read by the trace of RT-ARCH-1029)

/// The bundle a cable is in: none in the term track. A cable's connectors are made by
/// `connector_row`, which names no bundle, and no clause of a Verilog design assigns one, so the
/// flat cable's bundle (both connectors' bundle names, when equal) is none too. This is the one
/// place that changes if a clause ever names a bundle.
pub fn cable_bundle(_model: &Model, _cable_chain: &[LocalCell]) -> Option<String> {
    None
}

/// The length of one cable.
#[derive(Debug, Clone, PartialEq)]
pub enum CableLength {
    /// The authored length in metres (`CableTypes.length_nm`).
    Authored(f64),
    /// The authored reason the length is not known (RT-ARCH-794).
    Unknown(String),
    /// The distance between the two connector positions, in metres.
    Measured(f64),
}

/// The length of the cable `cable`: authored, authored unknown, or else measured between its two
/// connectors, whose positions come from the stored fixed routes (`positions`). The distance is
/// the flat rule itself ([`fabric_model::materialized::cable_length_m`]); an end with no position
/// is an error in flat's words.
pub fn cable_length_m(
    positions: Option<&super::fixed_routes_terms::StoredPositions<'_>>,
    cable: &CablePlacement,
) -> Result<CableLength> {
    if let Some(length) = cable.cable_type.length_nm {
        return Ok(CableLength::Authored(length.meters()));
    }
    if let Some(reason) = &cable.cable_type.length_unknown {
        return Ok(CableLength::Unknown(reason.clone()));
    }
    let mut ends = cable.connectors.clone();
    for connector in ends.iter_mut() {
        let at = positions
            .and_then(|positions| positions.position(&connector.id.to_string()))
            .with_context(|| format!("No length or position for connector '{}'", connector.id))?;
        connector.position = Some(fabric_model::PositionDef {
            x: at[0],
            y: at[1],
            z: at[2],
        });
    }
    let length = fabric_model::materialized::cable_length_m(
        &ends[0],
        &ends[1],
        fabric_model::MaterializeDefaults::default(),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))?;
    Ok(CableLength::Measured(length))
}

/// The length of a closed link: the sum of its segments' authored lengths, or unknown with the
/// segments that are, as the flat composition words it.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkLength {
    Authored(Length),
    Unknown(String),
}

/// What the flat edge of a closed link carries: its segments' public names in order, its one
/// length and medium, and the strands of a lane.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkFacts {
    pub segments: Vec<String>,
    pub length: LinkLength,
    pub medium: Option<CableMedium>,
    pub strands: u32,
    /// The segments whose length is not known, each with its authored reason, in link order.
    pub unknown_segments: Vec<(String, Option<String>)>,
}

impl PanelWires<'_> {
    /// The closed link that leaves the terminal `pin` of the part at `chain`: the cables it runs
    /// in order (the flat `segment_cable_ids`), the sum of their authored lengths (one unknown
    /// segment makes the link unknown, as `compose_paths` words it), the medium and the lane's
    /// strands, which every segment must agree on. Panel crossings add no length. `None` when no
    /// cable ends on the terminal. The cost is the link's own steps, never the design's.
    pub fn closed_link_facts(&self, chain: &[LocalCell], pin: u32) -> Result<Option<LinkFacts>> {
        self.link_facts_from(chain, pin, None)
    }

    /// Stock cable placements in a selected subtree, plus cables mated to its passive faces.
    pub(crate) fn scope_cables(&self, name: &str) -> Result<(BTreeSet<String>, usize)> {
        let Some(chain) = self.chain_of(&[], name) else {
            return Ok((BTreeSet::new(), 0));
        };
        let ex = Expander {
            src: &self.src,
            root: self.root,
        };
        let term = ex.term_of(&chain);
        let mut found = placements_below(&self.src, self.root, &chain, false, false, false)?;
        let mut cables: BTreeSet<_> = found.cables.into_iter().map(|cable| cable.path).collect();
        let kind = self.src.kind(term)?;
        if kind == Some(ComponentKind::Cable) {
            cables.insert(name.to_owned());
        }
        if kind == Some(ComponentKind::Panel)
            && self.src.data(term)?.passive.is_some()
            && !terms_along(&self.src, self.root, &chain)
                .into_iter()
                .take(chain.len())
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .map(|term| self.src.kind(term))
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .find_map(|kind| match kind {
                    Some(ComponentKind::Rack) => Some(false),
                    Some(kind) if kind.is_device() => Some(true),
                    _ => None,
                })
                .unwrap_or(false)
        {
            found.panels.push(Placed {
                path: name.to_owned(),
                chain,
            });
        }
        for panel in &found.panels {
            self.add_panel_face_cables(&panel.chain, &panel.path, &mut cables)?;
        }
        Ok((cables, found.panels.len()))
    }

    /// Cables bound to this panel's own faces, including cables held by sibling placements.
    pub fn panel_face_cables(&self, name: &str) -> Result<BTreeSet<String>> {
        let mut cables = BTreeSet::new();
        if let Some(chain) = self.chain_of(&[], name) {
            self.add_panel_face_cables(&chain, name, &mut cables)?;
        }
        Ok(cables)
    }

    fn add_panel_face_cables(
        &self,
        chain: &[LocalCell],
        name: &str,
        cables: &mut BTreeSet<String>,
    ) -> Result<()> {
        let ex = Expander {
            src: &self.src,
            root: self.root,
        };
        let panel_term = ex.term_of(chain);
        let mut bound = BTreeSet::new();
        for pin in self.src.data(panel_term)?.faces.values().map(|row| row.pin) {
            let start = Pinned {
                chain: chain.to_vec(),
                pin: LocalPin(pin),
            };
            for end in wiring::net_ends(&self.src, self.root, &start)?
                .into_iter()
                .flatten()
            {
                if end.kind == ComponentKind::Cable {
                    bound.insert(end.leaf.chain);
                }
            }
        }
        for chain in bound {
            let path = render_chain(&self.src, self.root, &chain);
            let (routes, _) = routes_through_cable(&self.src, &chain, &path)?;
            for connector in routes.connectors {
                if let (Some(cable), Some(port)) =
                    (connector.authored_cable_id, connector.bind_port)
                {
                    if port
                        .rsplit_once('/')
                        .is_some_and(|(owner, _)| owner == name)
                    {
                        cables.insert(cable);
                    }
                }
            }
        }
        Ok(())
    }

    /// The endpoints of the exact routes using one public physical cable segment.
    /// Follow its authored lanes to the terminal pairs without examining other placements.
    pub(crate) fn cable_route_endpoints(&self, name: &str) -> Result<BTreeSet<(String, String)>> {
        let Some(chain) = self.chain_of(&[], name).filter(|chain| !chain.is_empty()) else {
            return Ok(BTreeSet::new());
        };
        let ex = Expander {
            src: &self.src,
            root: self.root,
        };
        if render_chain(&self.src, self.root, &chain) != name
            || self.src.data(ex.term_of(&chain))?.cable.is_none()
        {
            return Ok(BTreeSet::new());
        }
        let (routes, _) = routes_through_cable(&self.src, &chain, name)?;
        Ok(routes
            .connections
            .into_iter()
            .filter(|connection| connection.segment_cable_ids.iter().any(|id| id == name))
            .map(|connection| (connection.src_path, connection.dst_path))
            .chain(
                routes
                    .fabric_links
                    .into_iter()
                    .filter(|link| link.segment_cable_ids.iter().any(|id| id == name))
                    .map(|link| (link.from_port, link.to_port)),
            )
            .collect())
    }

    /// The selected lane must end at the other terminal of the held graph edge.
    pub fn closed_link_between(&self, from: &str, to: &str) -> Result<Option<LinkFacts>> {
        let Some((chain, pin)) = self.port_terminal(from)? else {
            return Ok(None);
        };
        self.link_facts_from(&chain, pin, Some(to))
    }

    fn link_facts_from(
        &self,
        chain: &[LocalCell],
        pin: u32,
        destination: Option<&str>,
    ) -> Result<Option<LinkFacts>> {
        let start = Pinned {
            chain: chain.to_vec(),
            pin: LocalPin(pin),
        };
        Ok(closed_lane_facts(&self.src, self.root, &start, destination)?.map(|(_, facts)| facts))
    }
}

fn closed_lane_facts(
    src: &ModelSource<'_>,
    root: TermKey,
    start: &Pinned,
    destination: Option<&str>,
) -> Result<Option<(String, LinkFacts)>> {
    let ex = Expander { src, root };
    let Some(path) = super::wiring::lane_path(src, start)? else {
        return Ok(None);
    };
    // The flat composition walks a path from the end whose port is first in natural path
    // order (it visits the starts in that order and a path is taken once), so a link read from
    // the other end lists its segments the other way round.
    let from = super::wiring::render_terminal(src, root, &path.start)?;
    let to = super::wiring::render_terminal(src, root, &path.end)?;
    if destination.is_some_and(|wanted| wanted != to) {
        return Ok(None);
    }
    let mut cables: Vec<&Vec<LocalCell>> = path.cables().collect();
    if destination.is_none() && fabric_model::path_order::compare_paths(&to, &from).is_lt() {
        cables.reverse();
    }
    let mut segments = Vec::new();
    let mut unknown_segments: Vec<(String, Option<String>)> = Vec::new();
    let mut total = Length::ZERO;
    let mut unknown: Vec<String> = Vec::new();
    let mut first: Option<(CableMedium, u16)> = None;
    for cable in cables {
        let (cell, above) = cable.split_last().context("a segment names no cell")?;
        let term = ex.term_of(above);
        let child = src.child(term, *cell);
        let ty = src
            .data(child)?
            .cable
            .clone()
            .context("a segment has no type row")?;
        let id = render_chain(src, root, cable);
        let shape = (ty.medium, ty.lane_positions);
        ensure!(
            *first.get_or_insert(shape) == shape,
            "{}",
            crate::verilog_panels::STRAND_MEDIUM_MESSAGE
        );
        match (ty.length_nm, &ty.length_unknown) {
            (Some(length), _) => {
                total = total
                    .checked_add(length)
                    .context("passive cable path length exceeds native range")?;
            }
            (None, reason) => {
                unknown.push(format!("{id} ({})", reason.as_deref().unwrap_or("unknown")));
                unknown_segments.push((id.clone(), reason.clone()));
            }
        }
        segments.push(id);
    }
    let length = if unknown.is_empty() {
        LinkLength::Authored(total)
    } else {
        LinkLength::Unknown(format!("segment length unknown: {}", unknown.join("; ")))
    };
    Ok(Some((
        to,
        LinkFacts {
            segments,
            length,
            medium: first.map(|(medium, _)| medium),
            strands: first.map_or(0, |(_, positions)| u32::from(positions)),
            unknown_segments,
        },
    )))
}

/// One selected, verified physical lane. Traversal uses the same saved
/// closed path as explicit link detail.
pub(crate) fn packet_physical_lane(
    src: &ModelSource<'_>,
    start: &Pinned,
) -> Result<Option<(String, fabric_graph::CableId, u16)>> {
    let Some((peer, facts)) = closed_lane_facts(src, src.root(), start, None)? else {
        return Ok(None);
    };
    if facts.strands == 0 {
        return Ok(None);
    }
    let cable = crate::graph_lowering::segment_failure_domain_id(&facts.segments)?;
    Ok(Some((peer, cable, u16::try_from(facts.strands)?)))
}

#[cfg(test)]
mod panel_wire_path_tests {
    use super::*;
    use fabric_model::normalized::{Cell, Term};

    fn generated_panel_model() -> Model {
        let root = TermKey(0);
        let holder = TermKey(1);
        let variant = TermKey(2);
        let endpoint = TermKey(3);
        let cell = |name: String, child| Cell {
            name,
            child,
            specification: None,
            original_module: String::new(),
            source: String::new(),
        };
        let mut cells = vec![cell("rack".to_owned(), holder)];
        cells.extend((0..4096).map(|index| cell(format!("rack/panels[{index}]/panel"), variant)));
        Model {
            root,
            terms: [root, holder, variant, endpoint]
                .into_iter()
                .map(|term| {
                    (
                        term,
                        Term {
                            label: format!("term{}", term.0),
                            variant_of: (term == variant).then_some(holder),
                            reason: None,
                        },
                    )
                })
                .collect(),
            cells: BTreeMap::from([
                (root, cells),
                (holder, vec![cell("leaf".to_owned(), endpoint)]),
            ]),
            rows: BTreeMap::new(),
            placements: Vec::new(),
            placement_counts: BTreeMap::new(),
            variant_contexts: BTreeMap::new(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            placement_overrides: Vec::new(),
            root_facts: BTreeMap::new(),
            present: BTreeSet::new(),
            orders: BTreeMap::new(),
            ranks: BTreeMap::new(),
            components_indexed: false,
        }
    }

    #[test]
    fn complete_placement_names_preserve_cell_order_and_retry_a_dead_prefix() {
        use crate::build::root_checks::{self, PlacementNames};
        let mut model = generated_panel_model();
        let root = model.root;
        let holder = TermKey(1);
        let variant = TermKey(2);
        let mut direct = model.cells_of(holder)[0].clone();
        direct.name = "rack/leaf".to_owned();
        model.cells.get_mut(&root).unwrap().push(direct);
        // Historical cell identity is keyed by (term, ordinal). If two local
        // spellings coincide the original search keeps the first complete path.
        let mut same_name = model.cells_of(root)[0].clone();
        same_name.child = model.cells_of(holder)[0].child;
        model.cells.get_mut(&root).unwrap().push(same_name);
        let names = PlacementNames::new(&model);
        assert_eq!(names.find("rack").unwrap().unwrap(), [(root, LocalCell(0))]);
        assert_eq!(
            names.find("rack/leaf").unwrap().unwrap(),
            [(root, LocalCell(0)), (holder, LocalCell(0))]
        );
        for (index, ordinal) in [(0, 1), (4095, 4096), (0, 1)] {
            root_checks::reset_trips();
            let path = format!("rack/panels[{index}]/panel/leaf");
            assert_eq!(
                names.find(&path).unwrap().unwrap(),
                [(root, LocalCell(ordinal)), (variant, LocalCell(0))]
            );
            // Four prefixes at the root, three in the dead branch, one below the variant.
            assert_eq!(root_checks::trips().placement_name_probes, 8);
        }
        for absent in [
            "",
            "missing",
            "rack/leaf/",
            "rack/panels[4096]/panel/leaf",
            "rack/panels[0]/panel%2Fleaf",
        ] {
            assert_eq!(names.find(absent).unwrap(), None);
        }
    }

    #[test]
    fn panel_wire_paths_reuse_the_base_index_and_seek_the_longest_cell() {
        let model = generated_panel_model();
        let root = model.root;
        let holder = TermKey(1);
        let variant = TermKey(2);
        let endpoint = TermKey(3);
        let panel = PanelWires::new(&model);
        assert!(panel.cell_names.iter().all(|entry| entry.get().is_none()));
        for _ in 0..100 {
            assert_eq!(
                panel.chain_of(&[], "rack/panels[4095]/panel/leaf"),
                Some(vec![LocalCell(4096), LocalCell(0)])
            );
            assert!(panel
                .chain_of(&[], "rack/panels[4095]/panel%2Fleaf")
                .is_none());
        }
        let cached = panel.cell_names[root.0 as usize].get().unwrap();
        assert_eq!(cached.len(), 4097);
        assert_eq!(
            panel.cell_prefix(root, "rack/panels[4095]/panel", false),
            Some((LocalCell(0), "panels[4095]/panel"))
        );
        assert_eq!(
            panel.cell_prefix(root, "rack/panels[4095]/panel/nic0", false),
            Some((LocalCell(4096), "nic0"))
        );
        assert!(std::ptr::eq(
            cached,
            panel.cell_names[root.0 as usize].get().unwrap()
        ));
        assert!(panel.cell_names[holder.0 as usize].get().is_some());
        assert!(panel.cell_names[variant.0 as usize].get().is_none());
        assert!(panel.cell_names[endpoint.0 as usize].get().is_none());
    }

    #[test]
    fn cable_types_missing_length_uses_least_instance_path_and_preserves_incomplete_facts() {
        use crate::verilog;
        use crate::verilog_diagnostics::authoring_error;
        use fabric_verilog::{elaborate::Elaborator, project::Project};

        let dir = tempfile::tempdir().unwrap();
        let specs = serde_json::json!({
            "format": "computwin.specifications.v1",
            "components": [{
                "id": "fx.c_miss.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "fixture", "revision": "1"},
                "interfaces": {
                    "a": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]},"required":true},
                    "b": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]},"required":true}
                },
                "terminals": [
                    {"id": "a", "modes": ["eth100"], "connector": "LcDuplex"},
                    {"id": "b", "modes": ["eth100"], "connector": "LcDuplex"}
                ],
                "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}},
                "facts": {},
                "modes": [{
                    "id": "eth100",
                    "protocol": "ethernet",
                    "rate_bps": {"literal": 100_000_000_000u64},
                    "lanes": {"literal": 4}
                }]
            }]
        });
        std::fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        std::fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec="fx.c_miss.v1" *) module c_miss(inout wire a, b); endmodule
module sub_mod;
  wire w;
  c_miss c(.a(w), .b(w));
endmodule
module design;
  sub_mod s_b();
  sub_mod s_a();
endmodule
"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("design.json"),
            serde_json::json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"]
            })
            .to_string(),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        let project = Project::load(&entry).unwrap();
        let (registry, _) = verilog::read_specifications(&project).unwrap();
        let mut elaborator = Elaborator::default();
        elaborator.omit_index_copies = true;
        let blocks = elaborator
            .elaborate_blocks(&project, &Default::default())
            .unwrap();
        let cx = BuildCx::new(&blocks, &registry).unwrap();
        let c_term = cx
            .ids()
            .keys()
            .find(|&t| cx.ids().name(t) == "c_miss")
            .unwrap();
        let first_err = cx.get::<CableTypes>(c_term).unwrap_err();
        let second_err = cx.get::<CableTypes>(c_term).unwrap_err();
        for err in [&first_err, &second_err] {
            let msg = format!("{err:#}");
            assert!(
                msg.contains("missing cable length fact at s_a/c; fix the component specification"),
                "unexpected error: {msg}"
            );
            assert_eq!(authoring_error(err).class, "incomplete_facts");
        }
    }
}
