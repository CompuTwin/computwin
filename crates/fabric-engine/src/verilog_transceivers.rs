//! Explicit installed optics reuse native transceiver identity and physical face metadata.
use anyhow::{ensure, Context, Result};
use fabric_model::TransceiverDef;
use fabric_verilog::identity::escape;
use std::collections::BTreeSet;

/// The installed optics of one bound component at `owner`, validated against `catalog`: shared by
/// the flat lowering and the term track (`owner` is spelled by the caller).
pub(crate) fn transceivers_of(
    owner: &str,
    bound: &fabric_verilog::specification::BoundSpecification,
    catalog: &std::collections::BTreeMap<String, fabric_model::breakout::ConnectorSpec>,
) -> Result<Vec<TransceiverDef>> {
    let spec = &bound.specification;
    let mut out = Vec::new();
    for optic in &spec.transceivers {
        let partition = spec
            .port_capacity_partitions
            .iter()
            .find(|p| p.id == optic.partition)
            .context("installed transceiver partition is missing")?;
        // Lane faces own several slices; otherwise every slice is its own face.
        let link_partition = spec.lane_groups.is_empty()
            || crate::verilog_lanes::partition_is_links(spec, partition);
        let faces: Vec<Vec<&str>> = if link_partition {
            partition
                .slices
                .iter()
                .map(|s| vec![s.terminal.as_str()])
                .collect()
        } else {
            crate::verilog_lanes::faces(spec, partition)?
                .into_iter()
                .map(|(_, lanes)| lanes)
                .collect()
        };
        let path = |terminal: &str| format!("{owner}/{}", escape(terminal));
        let connectors: Vec<_> = faces.iter().map(|face| path(face[0])).collect();
        let connector_types = faces
            .iter()
            .map(|face| {
                let types = face
                    .iter()
                    .map(|lane| {
                        spec.terminals
                            .iter()
                            .find(|t| t.id == *lane)
                            .and_then(|t| t.connector.clone())
                            .context("installed transceiver face lacks connector geometry")
                    })
                    .collect::<Result<BTreeSet<_>>>()?;
                ensure!(
                    types.len() == 1,
                    "installed transceiver face mixes connector geometry"
                );
                Ok(types.into_iter().next().expect("one connector"))
            })
            .collect::<Result<Vec<_>>>()?;
        let connector_lane_ports = if link_partition {
            vec![]
        } else {
            faces
                .iter()
                .map(|face| face.iter().map(|lane| path(lane)).collect())
                .collect()
        };
        let id = format!("{owner}/{}", escape(&optic.id));
        let transceiver = TransceiverDef {
            id: id.clone(),
            catalog_ref: optic.catalog_ref.clone(),
            form_factor: Some(partition.form_factor.clone()),
            capacity_bps: partition.capacity_bps,
            bind_port: connectors
                .first()
                .context("installed transceiver has no physical faces")?
                .clone(),
            connector_ids: connectors,
            connector_types,
            connector_lane_ports,
            device_path: Some(owner.to_owned()),
            port_index: Some(optic.port_index),
            port_label: optic.port_label.clone(),
            part: optic
                .part_number
                .as_ref()
                .map(|part_number| fabric_model::PartSpec {
                    manufacturer: String::new(),
                    part_number: part_number.clone(),
                    sku: None,
                    vendor: None,
                    model: None,
                    description: None,
                    uom: "each".into(),
                    qty: 1,
                    tags: vec![],
                    unit_price: None,
                    currency: None,
                }),
        };
        transceiver
            .validate_physical_model(catalog)
            .with_context(|| format!("installed transceiver {id}"))?;
        out.push(transceiver);
    }
    Ok(out)
}
