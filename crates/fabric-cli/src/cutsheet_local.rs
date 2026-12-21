//! Cut-sheet port names that are local to their device (RT-ARCH-813).
//!
//! A real cut sheet names a port by the label printed on the faceplate or used by the network
//! operating system (`Ethernet1/49`, `swp1s0`), and the same label recurs on every switch. The
//! cut-sheet reader keys a port by its text alone, so it needs each cell to be the model's port
//! path, `<escaped device>/<escaped terminal>`. This module rewrites the port cells of a sheet
//! into that spelling and leaves every other cell as it was, so row numbers, columns and every
//! error the reader gives still name the author's own sheet. `init --from-cutsheet` resolves a
//! label against the specification a device is bound to; `diff --local-port-names` resolves it
//! against the design it compares with. Nothing is inferred from the shape of a label.

use anyhow::{bail, Context, Result};
use fabric_model::cutsheet::{CableStatus, CUTSHEET_DEVICES_FORMAT};
use fabric_model::identifier_escape::escape;
use fabric_model::FieldMapping;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::cli::CutSheetImportArgs;

/// The model port path of a terminal of a flat (top-level) device instance.
pub(crate) fn port_path(device: &str, terminal: &str) -> String {
    format!("{}/{}", escape(device), escape(terminal))
}

/// The columns of a sheet this module reads, found by the reader's own header rules.
struct Columns {
    a_device: usize,
    a_port: usize,
    b_device: usize,
    b_port: usize,
    status: Option<usize>,
}

fn find_columns(headers: &csv::StringRecord) -> Result<Columns> {
    let mapping = FieldMapping::default();
    let find = |name: &str| {
        headers
            .iter()
            .position(|header| mapping.resolve(header) == name)
    };
    let need = |name: &str| find(name).with_context(|| format!("missing '{name}' column"));
    Ok(Columns {
        a_device: need("a_device")?,
        a_port: need("a_port")?,
        b_device: need("b_device")?,
        b_port: need("b_port")?,
        status: find("status"),
    })
}

/// Whether the authored policies drop this status cell before any device is discovered.
pub(crate) fn status_cell_excluded(cell: &str, args: &CutSheetImportArgs) -> bool {
    use fabric_model::DecommissionedRowPolicy as D;
    use fabric_model::PlannedRowPolicy as P;
    match CableStatus::from_cell(cell) {
        Some(CableStatus::Decommissioned) => args.decommissioned == Some(D::Exclude),
        Some(CableStatus::Planned) => args.planned == Some(P::Exclude),
        _ => false,
    }
}

fn normalized(header: &str) -> String {
    header.trim().to_lowercase().replace(['-', ' '], "_")
}

/// Columns a cut sheet carries that the model has no field for: rack and U become placement
/// notes, labels stay in the sheet. A local-port-name import consumes them without an
/// `--ignore-column`.
pub(crate) const LOCATION_COLUMNS: [&str; 4] = ["a_rack", "a_u", "b_rack", "b_u"];
pub(crate) const LABEL_COLUMNS: [&str; 4] = ["a_label", "b_label", "a_faceplate", "b_faceplate"];

/// The headers of `bytes` that are location or label columns and are not already listed in
/// `ignored`, as the exact header texts the reader matches.
pub(crate) fn consumed_columns(bytes: &[u8], ignored: &[String]) -> Result<Vec<String>> {
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(bytes);
    let mapping = FieldMapping::default();
    let mut consumed = Vec::new();
    for header in reader.headers().context("failed to read CSV headers")? {
        let key = normalized(header);
        if mapping.resolve(header) == "unknown"
            && (LOCATION_COLUMNS.contains(&key.as_str()) || LABEL_COLUMNS.contains(&key.as_str()))
            && !ignored.iter().any(|listed| listed == header)
        {
            consumed.push(header.to_string());
        }
    }
    Ok(consumed)
}

/// A sheet with its port cells rewritten.
pub(crate) struct QualifiedSheet {
    pub csv: Vec<u8>,
    /// Every device named by a row the policies keep.
    pub devices: BTreeSet<String>,
    /// The device and the sheet's own label of every rewritten port path.
    labels: BTreeMap<String, (String, String)>,
}

impl QualifiedSheet {
    /// `message` with each rewritten port path (`device:path`) put back to the sheet's own
    /// spelling (`device:label`), so an error from the reader names what the author wrote.
    pub fn restore_labels(&self, message: &str) -> String {
        let mut text = message.to_string();
        for (path, (device, label)) in &self.labels {
            text = text.replace(&format!("{device}:{path}"), &format!("{device}:{label}"));
        }
        text
    }
}

/// What a port label resolved to.
pub(crate) struct ResolvedPort {
    /// The model port path to write into the cell.
    pub path: String,
}

/// Rewrite the `a_port` and `b_port` cells of every kept row into model port paths with
/// `resolve(device, label)`. Rows the policies exclude, blank rows and every other cell are
/// copied unchanged. All unresolved labels are reported together and nothing is returned.
pub(crate) fn qualify_ports(
    bytes: &[u8],
    args: &CutSheetImportArgs,
    resolve: &mut dyn FnMut(&str, &str) -> Result<ResolvedPort, String>,
) -> Result<QualifiedSheet> {
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(bytes);
    let headers = reader
        .headers()
        .context("failed to read CSV headers")?
        .clone();
    let columns = find_columns(&headers)?;
    let mut writer = csv::WriterBuilder::new()
        .flexible(true)
        .from_writer(Vec::new());
    writer.write_record(&headers)?;
    let mut devices = BTreeSet::new();
    let mut labels = BTreeMap::new();
    let mut problems = Vec::new();
    for (index, record) in reader.records().enumerate() {
        let row = index + 2;
        let record = record.with_context(|| format!("CSV row {row}"))?;
        let cell = |column: usize| record.get(column).unwrap_or("");
        let excluded = columns
            .status
            .is_some_and(|status| status_cell_excluded(cell(status), args));
        let named = [
            columns.a_device,
            columns.a_port,
            columns.b_device,
            columns.b_port,
        ]
        .iter()
        .all(|column| !cell(*column).is_empty());
        if excluded || !named {
            // The reader dispositions an excluded or blank row and rejects an incomplete one.
            writer.write_record(&record)?;
            continue;
        }
        let mut rewritten: Vec<String> = record.iter().map(str::to_string).collect();
        for (device_column, port_column) in [
            (columns.a_device, columns.a_port),
            (columns.b_device, columns.b_port),
        ] {
            let device = cell(device_column);
            devices.insert(device.to_string());
            match resolve(device, cell(port_column)) {
                Ok(port) => {
                    labels.insert(
                        port.path.clone(),
                        (device.to_string(), cell(port_column).to_string()),
                    );
                    rewritten[port_column] = port.path;
                }
                Err(problem) => problems.push(format!("row {row}: {problem}")),
            }
        }
        writer.write_record(&rewritten)?;
    }
    if !problems.is_empty() {
        bail!(
            "{} port label{} do not resolve:\n  {}",
            problems.len(),
            if problems.len() == 1 { "" } else { "s" },
            problems.join("\n  ")
        );
    }
    Ok(QualifiedSheet {
        csv: writer.into_inner().context("failed to write the sheet")?,
        devices,
        labels,
    })
}

/// One device's authored class, for the reader's device metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeviceClass {
    /// `compute` or `switch`.
    pub kind: &'static str,
    pub tier: Option<String>,
    pub height_u: Option<u32>,
}

/// Device metadata for the reader: the author's `--devices` file as given, the classes a
/// specification binding supplies, and (only where the caller accepts an unclassified device)
/// a `compute` entry for every other device so the reader can proceed. That entry is only a key
/// for the reader: the caller never reports it as the device's class.
///
/// `drop_absent` removes the author's entries for devices no kept row names, and returns their
/// names, instead of letting the reader reject them.
pub(crate) fn device_metadata_file(
    user: Option<&Path>,
    present: &BTreeSet<String>,
    bound: &BTreeMap<String, DeviceClass>,
    fill_unclassified: bool,
    drop_absent: bool,
) -> Result<(Option<tempfile::NamedTempFile>, Vec<String>)> {
    if user.is_none() && bound.is_empty() && !fill_unclassified {
        return Ok((None, Vec::new()));
    }
    let mut document = match user {
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("failed to read device metadata {}", path.display()))?;
            serde_json::from_str::<Value>(&text)
                .with_context(|| format!("device metadata {} is not JSON", path.display()))?
        }
        None => json!({"format": CUTSHEET_DEVICES_FORMAT, "devices": []}),
    };
    let object = document
        .as_object_mut()
        .context("device metadata must be a JSON object")?;
    let devices = object
        .entry("devices")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .context("device metadata `devices` must be a list")?;
    let mut absent = Vec::new();
    if drop_absent {
        devices.retain(|entry| {
            let name = entry.get("name").and_then(Value::as_str).unwrap_or("");
            let keep = present.contains(name);
            if !keep {
                absent.push(name.to_string());
            }
            keep
        });
    }
    let listed: BTreeSet<String> = devices
        .iter()
        .filter_map(|entry| entry.get("name").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    for (name, class) in bound {
        if present.contains(name) && !listed.contains(name) {
            let mut entry = json!({"name": name, "type": class.kind});
            if let Some(tier) = &class.tier {
                entry["tier"] = json!(tier);
            }
            if let Some(height) = class.height_u {
                entry["height_u"] = json!(height);
            }
            devices.push(entry);
        }
    }
    if fill_unclassified {
        let known: BTreeSet<String> = devices
            .iter()
            .filter_map(|entry| entry.get("name").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        for name in present.difference(&known) {
            devices.push(json!({"name": name, "type": "compute"}));
        }
    }
    let mut file = tempfile::Builder::new()
        .prefix("computwin-devices-")
        .suffix(".json")
        .tempfile()
        .context("failed to create the device metadata file")?;
    std::io::Write::write_all(&mut file, serde_json::to_string(&document)?.as_bytes())?;
    absent.sort();
    Ok((Some(file), absent))
}
