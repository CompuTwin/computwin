//! The device detail bodies of one address, from the terms (RT-ARCH-1039, V1-VD): the bodies
//! of `/api/switch*`, `/api/compute/:path`, `/api/panel/:id` and `/api/detail`, built by the
//! flat session's own builders over the records of the placement the address resolves to and the
//! routes that reach it (`fabric_engine::scoped_detail`). No global index, no listing of
//! placements.
use crate::packed::{cable_entity_detail, connector_entity_detail, EntityDetail};
use crate::term::TermModel;
use crate::term_scope::PARTS;
use anyhow::Result;
use fabric_engine::detail::{ComputeDetailResponse, PanelDetailResponse, SwitchDetailResponse};
use fabric_model::connector_id::ConnectorId;

impl TermModel {
    pub fn switch_detail(&self, path: &str) -> Result<Option<SwitchDetailResponse>> {
        self.scoped()?.switch_detail_at(path, PARTS)
    }

    pub fn compute_detail(&self, path: &str) -> Result<Option<ComputeDetailResponse>> {
        self.scoped()?.compute_detail_at(path, PARTS)
    }

    pub fn panel_detail(&self, path: &str) -> Result<Option<PanelDetailResponse>> {
        self.scoped()?.panel_detail_at(path, PARTS)
    }

    /// `GET /api/detail?kind&address`: the entity's metadata. A named cable
    /// connector carries its owner in its address. A supplied hint must agree.
    pub fn entity_detail(
        &self,
        kind: &str,
        address: &str,
        cable: Option<&str>,
    ) -> Result<Option<EntityDetail>> {
        let scoped = self.scoped()?;
        match kind {
            "rack" | "device" | "panel" => {
                let Ok(at) = scoped.placement_of_path(address) else {
                    return Ok(None);
                };
                let view = scoped.parts(&at, PARTS)?;
                Ok(crate::packed::build_entity_detail(kind, address, &view))
            }
            "cable" => Ok(scoped
                .cable_record(address, PARTS)
                .ok()
                .map(|record| cable_entity_detail(&record.cable))),
            "connector" => {
                let cables: Vec<String> = match (ConnectorId::parse(address), cable) {
                    (ConnectorId::PanelFace(face), _) => scoped
                        .panel_face_cables(&face.panel_path)?
                        .remove(address)
                        .unwrap_or_default(),
                    (_, Some(cable)) => vec![cable.to_owned()],
                    // Native cable rows spell the connector as the canonical
                    // cable path followed by one escaped face name.
                    (ConnectorId::Opaque(_), None) => address
                        .rsplit_once('/')
                        .filter(|(owner, face)| !owner.is_empty() && !face.is_empty())
                        .map(|(owner, _)| owner.to_owned())
                        .into_iter()
                        .collect(),
                    _ => Vec::new(),
                };
                for held in cables {
                    let Ok(routes) = scoped.cable_routes(&held) else {
                        continue;
                    };
                    for connector in routes.connectors {
                        if connector.id.to_string() == address {
                            return Ok(Some(connector_entity_detail(
                                address,
                                &connector.connector_type,
                                connector.bind_port,
                            )));
                        }
                    }
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }
}
