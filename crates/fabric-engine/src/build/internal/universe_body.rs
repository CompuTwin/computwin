//! Authored part and child bodies shared by complete bare universes.
//! Coordinates a body receives from its parent belong to the frame, not here.
use super::{role, Bound, BuildCx, Fact, LocalCell, LocalWiring, OwnPartWiring, TermKey};
use crate::verilog::{
    auxiliary_switch_kind, compute_def, hierarchy_node_kind, logical_plane_ordinal, port_banks,
    switch_def,
};
use anyhow::{ensure, Context, Result};
use fabric_model::{schema::NodeKind, ComputeDef, FabricDef, GraphHierarchyNodeDef, SwitchDef};
use fabric_verilog::{
    identity::PathSegment,
    specification::{BoundSpecification, ComponentKind, ParameterValue},
};
use std::{collections::BTreeMap, sync::Arc};

pub(super) struct BodyCells;

#[derive(Clone)]
pub(super) struct BodyCell {
    pub(super) slot: LocalCell,
    pub(super) term: TermKey,
    pub(super) path: String,
    pub(super) name: String,
    pub(super) segments: Vec<PathSegment>,
    pub(super) component: bool,
    pub(super) descend: bool,
    pub(super) leaf: bool,
}

impl Fact for BodyCells {
    type Key = TermKey;
    type Value = Vec<BodyCell>;
    const NAME: &'static str = "BodyCells";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let ids = cx.ids();
        ids.block(term)
            .cells
            .iter()
            .enumerate()
            .map(|(index, cell)| {
                let slot = LocalCell(index as u32);
                let child = ids.child(term, slot);
                let (component, descend) = role(cx, child)?;
                Ok(BodyCell {
                    slot,
                    term: child,
                    path: ids.paths(term).render(slot),
                    name: cell.local_name.clone(),
                    segments: cell.segments.clone(),
                    component,
                    descend,
                    leaf: ids.block(child).cells.is_empty(),
                })
            })
            .collect()
    }
}

pub(super) struct BodyPart;

pub(super) struct PartBody {
    pub(super) bound: Arc<BoundSpecification>,
    pub(super) wiring: Arc<LocalWiring>,
    pub(super) service_parameters: Option<BTreeMap<String, ParameterValue>>,
    hierarchy: Option<(NodeKind, Option<u32>)>,
    device: Device,
}

enum Device {
    Compute(Box<ComputeDef>),
    Switch(Box<SwitchDef>, Option<NodeKind>),
    None,
}

impl Fact for BodyPart {
    type Key = TermKey;
    type Value = PartBody;
    const NAME: &'static str = "BodyPart";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<PartBody> {
        let bound = cx.get::<Bound>(term)?;
        let bound = bound
            .as_ref()
            .as_ref()
            .context("an entered body is bound")?;
        let wiring = cx.get::<OwnPartWiring>(term)?;
        // Unknown local faces keep the complete placed validator and its
        // actual path and precedence.
        ensure!(
            wiring.terminal_fault.is_none(),
            "a shared body needs valid terminal wires"
        );
        let hierarchy = hierarchy_node_kind(&bound.specification)
            .map(|kind| logical_plane_ordinal(bound).map(|plane| (kind, plane)))
            .transpose()?;
        let (ports, nvlink_ports) = port_banks("", bound)?;
        let device = match bound.specification.kind {
            ComponentKind::Computer => {
                Device::Compute(Box::new(compute_def("", "", bound, ports, nvlink_ports)?))
            }
            ComponentKind::Switch => Device::Switch(
                Box::new(switch_def("", "", bound, ports)?),
                auxiliary_switch_kind(&bound.specification),
            ),
            _ => Device::None,
        };
        let service_parameters = (!bound.specification.service_resources.is_empty()).then(|| {
            cx.design().modules[cx.ids().name(term)]
                .typed_parameters
                .clone()
        });
        Ok(PartBody {
            bound: Arc::clone(bound),
            wiring,
            service_parameters,
            hierarchy,
            device,
        })
    }
}

impl PartBody {
    /// Only the emitted device and port rows receive their actual placed paths.
    pub(super) fn emit(
        &self,
        fabric: &mut FabricDef,
        siblings: &mut BTreeMap<Option<String>, u32>,
        path: &str,
        local: &str,
        enclosing: &mut Option<String>,
    ) -> Result<()> {
        if let Some((kind, plane)) = &self.hierarchy {
            let sibling = siblings.entry(enclosing.clone()).or_default();
            fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
                local_id: local.to_owned(),
                path: path.to_owned(),
                parent_path: enclosing.clone(),
                kind: kind.clone(),
                logical_plane_ordinal: *plane,
                sibling_order: *sibling,
                traversal_order: fabric.graph_hierarchy.len().try_into()?,
            });
            *sibling += 1;
            *enclosing = Some(path.to_owned());
        }
        match &self.device {
            Device::Compute(template) => {
                let mut placed = (**template).clone();
                placed.name = local.to_owned();
                placed.path = path.to_owned();
                for port in placed.ports.iter_mut().chain(&mut placed.nvlink_ports) {
                    port.path.insert_str(0, path);
                }
                fabric.computes.push(placed);
            }
            Device::Switch(template, auxiliary) => {
                let mut placed = (**template).clone();
                placed.name = local.to_owned();
                placed.path = path.to_owned();
                for port in &mut placed.ports {
                    port.path.insert_str(0, path);
                }
                if let Some(kind) = auxiliary {
                    fabric
                        .auxiliary_switch_kinds
                        .insert(path.to_owned(), kind.clone());
                }
                fabric.switches.push(placed);
            }
            Device::None => {}
        }
        Ok(())
    }
}
