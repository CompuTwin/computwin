//! Wiring observations for the bounded native diagnostic fixtures. The independent
//! expected topology and failure controls live in native_gate.py.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{ensure, Context, Result};
use fabric_engine::{model_store, scoped_records::ScopedRecords};
use fabric_model::{normalized::Table, SwitchTierDef};
use serde_json::json;

fn main() -> Result<()> {
    let directory = PathBuf::from(std::env::args_os().nth(1).context("missing saved model")?);
    let seal =
        model_store::Seal::from_json(&std::fs::read(directory.join(model_store::SEAL_FILE))?)?;
    let model = model_store::read_sealed(&directory.join(model_store::MODEL_FILE), &seal)?;
    let records = ScopedRecords::new(Arc::new(model))?;
    let tiers: Vec<SwitchTierDef> = records
        .model()
        .root_facts
        .get("switch_tiers")
        .map(|value| serde_json::from_value(value.clone()))
        .transpose()?
        .unwrap_or_default();
    let mut switches = BTreeMap::new();
    let mut auxiliary = BTreeMap::new();
    let mut links = Vec::new();
    let mut pending = vec![String::new()];
    while let Some(address) = pending.pop() {
        let at = records.placement(&address)?;
        for child in records.children(&at) {
            pending.push(if address.is_empty() {
                child.name
            } else {
                format!("{address}/{}", child.name)
            });
        }
        if records.has_disclosure_rows(at.term, Table::Switches)
            || records.has_disclosure_rows(at.term, Table::AuxiliarySwitchKinds)
        {
            let parts = records.parts_fabric(&at, false)?;
            for switch in parts.switches {
                ensure!(
                    switches.insert(switch.path, switch.tier).is_none(),
                    "duplicate switch placement"
                );
            }
            for (path, kind) in parts.auxiliary_switch_kinds {
                ensure!(
                    auxiliary.insert(path, kind).is_none(),
                    "duplicate auxiliary switch"
                );
            }
        }
        for cable in records.cable_paths_in(&at) {
            for connection in records.cable_connections(&cable)? {
                // A completed path crossing panels occurs at every constituent segment.
                if connection.segment_cable_ids.first() == Some(&cable) {
                    links.push([connection.src_path, connection.dst_path]);
                }
            }
        }
    }
    serde_json::to_writer(
        std::io::stdout().lock(),
        &json!({
            "tiers": tiers.into_iter().map(|tier| tier.name).collect::<Vec<_>>(),
            "switches": switches, "auxiliary": auxiliary, "links": links,
        }),
    )?;
    Ok(())
}
