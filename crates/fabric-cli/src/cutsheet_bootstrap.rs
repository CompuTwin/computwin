//! `computwin init --from-cutsheet SHEET.csv OUT_DIR`: write the first design of an existing
//! datacenter from its cut sheet (RT-ARCH-813).
//!
//! The command writes ordinary source and never runs again over it: `design.v` with one
//! instance per device and one link instance per cable row, `design.json`, `specifications.json`
//! with a stand-in stub for every device and cable the sheet names, `constraints.tcl` and a
//! `TODO.md` that lists every fact the sheet could not give. Nothing is inferred: a device's
//! class comes only from `--devices` or from the specification it is bound to, a port's
//! terminal only from that specification's faceplate numbering, and every device without
//! either is a stand-in stub whose class is listed as unresolved.

use anyhow::{bail, ensure, Context, Result};
use fabric_model::cutsheet::{CutSheetOptions, CUTSHEET_DEVICES_FORMAT};
use fabric_model::faceplate_numbering::FaceplateNumbering;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::cli::CutSheetImportArgs;
use crate::cutsheet_local::{
    consumed_columns, device_metadata_file, port_path, qualify_ports, status_cell_excluded,
    DeviceClass, ResolvedPort,
};

/// The format of a `--bind` file.
pub(crate) const BINDINGS_FORMAT: &str = "computwin.cutsheet-bindings/v1";

/// The files `init --from-cutsheet` writes; none may exist.
const OUTPUT_FILES: [&str; 5] = [
    "design.json",
    "design.v",
    "specifications.json",
    "constraints.tcl",
    "TODO.md",
];

/// Switch tiers a specification can state.
fn medium_str(medium: fabric_model::CableMedium) -> &'static str {
    match medium {
        fabric_model::CableMedium::Fiber => "fiber",
        fabric_model::CableMedium::Copper => "copper",
    }
}

const SWITCH_TIERS: [&str; 8] = [
    "access",
    "endpoint",
    "leaf",
    "spine",
    "core",
    "processor",
    "compute",
    "nvlink",
];

#[derive(clap::Args)]
#[command(
    after_help = "See computwin init --help for a CSV header, a sample row and the device roles JSON."
)]
pub(crate) struct BootstrapArgs {
    /// CSV with one physical link per row.
    pub sheet: PathBuf,
    /// New directory for the editable design and TODO.md.
    #[arg(long = "design", default_value = "network")]
    pub out_dir: PathBuf,
    #[arg(
        long,
        help = "Explicit device roles in a computwin.cutsheet-devices/v1 JSON document"
    )]
    pub devices: Option<PathBuf>,
    #[arg(long, help = "Optional vendor specification bindings")]
    pub bind: Option<PathBuf>,
    #[arg(long, help = "Common medium if omitted from the sheet")]
    pub medium: Option<fabric_model::CableMedium>,
    /// Ignore these extra CSV columns, separated by commas.
    #[arg(long = "ignore-column", value_delimiter = ',')]
    pub ignored_columns: Vec<String>,
    /// Name of the generated design.
    #[arg(long, default_value = "cutsheet")]
    pub name: String,
    #[command(flatten)]
    pub import: CutSheetImportArgs,
}

// ---------------------------------------------------------------------------------------------
// Bindings: devices bound to existing vendor specifications

/// A vendor specification a device is bound to, read as the facts the bootstrap needs.
struct BoundSpec {
    id: String,
    /// How design.json names the file that holds it.
    manifest_entry: String,
    kind: String,
    tier: Option<String>,
    height_u: Option<u32>,
    /// Interface name and its terminals in bit order.
    interfaces: Vec<(String, Vec<String>)>,
    terminals: BTreeSet<String>,
    /// Faceplate label to terminal.
    labels: BTreeMap<String, String>,
    /// Mode ids of each terminal, and every mode definition by id.
    terminal_modes: BTreeMap<String, Vec<String>>,
    modes: BTreeMap<String, Value>,
}

impl BoundSpec {
    fn class(&self) -> Result<DeviceClass> {
        match self.kind.as_str() {
            "computer" => Ok(DeviceClass {
                kind: "compute",
                tier: None,
                height_u: self.height_u,
            }),
            "switch" => {
                let tier = self.tier.clone().with_context(|| {
                    format!("specification {} is a switch without a switch_tier", self.id)
                })?;
                Ok(DeviceClass {
                    kind: "switch",
                    tier: Some(tier),
                    height_u: self.height_u,
                })
            }
            other => bail!(
                "specification {} has kind {other}; only a computer or a switch can be bound to a cut-sheet device",
                self.id
            ),
        }
    }

    /// The terminal a sheet label names on a device bound to this specification.
    fn terminal(&self, device: &str, label: &str) -> Result<String, String> {
        if let Some(terminal) = self.labels.get(label) {
            return Ok(terminal.clone());
        }
        if self.labels.is_empty() && self.terminals.contains(label) {
            return Ok(label.to_string());
        }
        Err(if self.labels.is_empty() {
            format!(
                "device {device} is bound to {}, which has no faceplate numbering and no terminal named {label:?}; its specification does not record the vendor's port names",
                self.id
            )
        } else {
            format!(
                "device {device} is bound to {}, whose faceplate numbering has no label {label:?}; labels match exactly",
                self.id
            )
        })
    }
}

#[derive(Default)]
struct Bindings {
    specs: BTreeMap<String, BoundSpec>,
    devices: BTreeMap<String, String>,
}

fn resolve_spec_file(entry: &str, base: &Path) -> Result<(PathBuf, String)> {
    if let Some(rest) = entry.strip_prefix(fabric_verilog::project::BUNDLED_PREFIX) {
        let root = fabric_verilog::project::bundled_root()?;
        return Ok((root.join(rest), entry.to_string()));
    }
    let path = base.join(entry);
    let canonical = path
        .canonicalize()
        .with_context(|| format!("specification file {} not found", path.display()))?;
    // A file inside the bundled tree is named by its bundled: spelling, so the design runs
    // from any directory.
    if let Ok(root) = fabric_verilog::project::bundled_root() {
        if let Ok(root) = root.canonicalize() {
            if let Ok(rest) = canonical.strip_prefix(&root) {
                return Ok((
                    canonical.clone(),
                    format!(
                        "{}{}",
                        fabric_verilog::project::BUNDLED_PREFIX,
                        rest.display()
                    ),
                ));
            }
        }
    }
    Ok((canonical.clone(), canonical.display().to_string()))
}

fn relative_to(dir: &Path, file: &Path) -> String {
    let dir: Vec<_> = dir.components().collect();
    let file_parts: Vec<_> = file.components().collect();
    let common = dir
        .iter()
        .zip(&file_parts)
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts: Vec<String> = vec!["..".to_string(); dir.len() - common];
    parts.extend(
        file_parts[common..]
            .iter()
            .map(|part| part.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join("/")
}

fn load_bindings(path: &Path, out_dir: &Path) -> Result<Bindings> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read --bind {}", path.display()))?;
    let document: Value = serde_json::from_str(&text)
        .with_context(|| format!("--bind {} is not JSON", path.display()))?;
    let object = document
        .as_object()
        .context("--bind must be a JSON object")?;
    match object.get("format").and_then(Value::as_str) {
        Some(BINDINGS_FORMAT) => {}
        Some(other) => bail!(
            "{}",
            fabric_model::format_id::unsupported_format(
                "cut-sheet bindings",
                other,
                BINDINGS_FORMAT
            )
        ),
        None => bail!("--bind requires format {BINDINGS_FORMAT}"),
    }
    for key in object.keys() {
        ensure!(
            ["format", "specifications", "devices"].contains(&key.as_str()),
            "--bind has unknown field {key:?}"
        );
    }
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let mut by_id: BTreeMap<String, (Value, String)> = BTreeMap::new();
    for entry in object
        .get("specifications")
        .and_then(Value::as_array)
        .context("--bind needs a `specifications` list of specification files")?
    {
        let entry = entry
            .as_str()
            .context("a specification entry must be a path")?;
        let (file, bundled_or_abs) = resolve_spec_file(entry, base)?;
        let text = std::fs::read_to_string(&file)
            .with_context(|| format!("failed to read specification file {}", file.display()))?;
        let spec_document: Value = serde_json::from_str(&text)
            .with_context(|| format!("{} is not JSON", file.display()))?;
        let manifest_entry = if bundled_or_abs.starts_with(fabric_verilog::project::BUNDLED_PREFIX)
        {
            bundled_or_abs
        } else {
            relative_to(
                &out_dir
                    .canonicalize()
                    .unwrap_or_else(|_| out_dir.to_path_buf()),
                &file,
            )
        };
        for component in spec_document
            .get("components")
            .and_then(Value::as_array)
            .with_context(|| format!("{} has no components", file.display()))?
        {
            if let Some(id) = component.get("id").and_then(Value::as_str) {
                by_id.insert(id.to_string(), (component.clone(), manifest_entry.clone()));
            }
        }
    }
    let mut bindings = Bindings::default();
    for entry in object
        .get("devices")
        .and_then(Value::as_array)
        .context("--bind needs a `devices` list")?
    {
        let id = entry
            .get("specification")
            .and_then(Value::as_str)
            .context("every --bind device entry needs a `specification` id")?;
        let names = entry
            .get("names")
            .and_then(Value::as_array)
            .context("every --bind device entry needs a `names` list")?;
        if !bindings.specs.contains_key(id) {
            let (component, manifest_entry) = by_id.get(id).with_context(|| {
                format!("--bind names specification {id}, which none of its files defines")
            })?;
            bindings.specs.insert(
                id.to_string(),
                read_bound_spec(id, component, manifest_entry)?,
            );
        }
        for name in names {
            let name = name.as_str().context("a device name must be a string")?;
            if let Some(previous) = bindings.devices.insert(name.to_string(), id.to_string()) {
                bail!("--bind binds device {name} twice ({previous} and {id})");
            }
        }
    }
    Ok(bindings)
}

fn read_bound_spec(id: &str, component: &Value, manifest_entry: &str) -> Result<BoundSpec> {
    let kind = component
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let terminals_array = component
        .get("terminals")
        .and_then(Value::as_array)
        .with_context(|| format!("specification {id} has no terminals"))?;
    ensure!(
        terminals_array.iter().all(|terminal| terminal.get("export").is_none()),
        "specification {id} is a wrapper (its terminals are exports of inner instances); bind a leaf device specification"
    );
    let terminals: BTreeSet<String> = terminals_array
        .iter()
        .filter_map(|terminal| terminal.get("id").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    let terminal_modes: BTreeMap<String, Vec<String>> = terminals_array
        .iter()
        .filter_map(|terminal| {
            Some((
                terminal.get("id")?.as_str()?.to_string(),
                terminal
                    .get("modes")?
                    .as_array()?
                    .iter()
                    .filter_map(|mode| mode.as_str().map(str::to_string))
                    .collect(),
            ))
        })
        .collect();
    let modes: BTreeMap<String, Value> = component
        .get("modes")
        .and_then(Value::as_array)
        .map(|modes| {
            modes
                .iter()
                .filter_map(|mode| Some((mode.get("id")?.as_str()?.to_string(), mode.clone())))
                .collect()
        })
        .unwrap_or_default();
    let mut interfaces = Vec::new();
    for (name, interface) in component
        .get("interfaces")
        .and_then(Value::as_object)
        .with_context(|| format!("specification {id} has no interfaces"))?
    {
        let binding = interface.get("binding").unwrap_or(&Value::Null);
        ensure!(
            binding.get("kind").and_then(Value::as_str) == Some("fixed"),
            "specification {id} interface {name} is not a fixed binding"
        );
        ensure!(
            interface
                .get("direction")
                .and_then(Value::as_str)
                .unwrap_or("inout")
                == "inout",
            "specification {id} interface {name} is not inout"
        );
        let list: Vec<String> = binding
            .get("terminals")
            .and_then(Value::as_array)
            .with_context(|| format!("specification {id} interface {name} has no terminals"))?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        interfaces.push((name.clone(), list));
    }
    let groups: Vec<FaceplateNumbering> = match component.get("faceplate_numbering") {
        Some(value) => serde_json::from_value(value.clone())
            .with_context(|| format!("specification {id} faceplate_numbering"))?,
        None => Vec::new(),
    };
    let labels: BTreeMap<String, String> =
        fabric_model::faceplate_numbering::faceplate_labels(&groups)
            .map_err(|error| anyhow::anyhow!("specification {id}: {error}"))?
            .into_iter()
            .map(|(terminal, label)| (label, terminal))
            .collect();
    Ok(BoundSpec {
        id: id.to_string(),
        manifest_entry: manifest_entry.to_string(),
        kind,
        tier: component
            .get("switch_tier")
            .and_then(Value::as_str)
            .map(str::to_string),
        height_u: component
            .pointer("/facts/rack_units/value/literal")
            .and_then(Value::as_u64)
            .and_then(|height| u32::try_from(height).ok()),
        interfaces,
        terminals,
        labels,
        terminal_modes,
        modes,
    })
}

// ---------------------------------------------------------------------------------------------
// The sheet's rows

/// One kept cable row, with the facts the reader has already validated.
struct Row {
    row_number: usize,
    cable_id: String,
    a_device: String,
    a_label: String,
    b_device: String,
    b_label: String,
    /// The connector of the A end and of the B end of the cable (RT-ARCH-974).
    connector_a: String,
    connector_b: String,
    strands: u16,
    length_mm: Option<u64>,
    medium: String,
    modes: Vec<Mode>,
}

/// Rack and U named by the location columns, per device.
#[derive(Default)]
struct Placement {
    /// device -> (rack, u) observations with the row that gave them.
    seen: BTreeMap<String, BTreeSet<(String, String)>>,
}

fn normalized(header: &str) -> String {
    header.trim().to_lowercase().replace(['-', ' '], "_")
}

fn read_rows(
    bytes: &[u8],
    args: &CutSheetImportArgs,
    medium: Option<&str>,
) -> Result<(Vec<Row>, Placement)> {
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(bytes);
    let headers = reader.headers()?.clone();
    let mapping = fabric_model::FieldMapping::default();
    let field = |name: &str| {
        headers
            .iter()
            .position(|header| mapping.resolve(header) == name)
    };
    let named = |name: &str| headers.iter().position(|header| normalized(header) == name);
    let column = |name: &str| field(name).with_context(|| format!("missing '{name}' column"));
    let (cable_id, a_device, a_port, b_device, b_port) = (
        column("cable_id")?,
        column("a_device")?,
        column("a_port")?,
        column("b_device")?,
        column("b_port")?,
    );
    if headers
        .iter()
        .any(|header| mapping.resolve(header) == "connector_type")
    {
        bail!("{}", fabric_model::cutsheet::CUT_SHEET_ONE_CONNECTOR);
    }
    let (connector_a, connector_b, strands, length, medium_column, status) = (
        column("connector_a")?,
        column("connector_b")?,
        column("strands")?,
        field("length_m"),
        field("medium"),
        field("status"),
    );
    let mut rows = Vec::new();
    let mut placement = Placement::default();
    for (index, record) in reader.records().enumerate() {
        let row_number = index + 2;
        let record = record?;
        let cell = |column: usize| record.get(column).unwrap_or("").to_string();
        if cell(cable_id).is_empty()
            || status.is_some_and(|status| status_cell_excluded(&cell(status), args))
        {
            continue;
        }
        let length_mm = if let Some(raw) =
            length.and_then(|i| record.get(i)).filter(|v| !v.is_empty())
        {
            let metres: f64 = raw
                .parse()
                .with_context(|| format!("row {row_number}: length_m"))?;
            let mm = metres * 1000.0;
            ensure!(
                (mm - mm.round()).abs() < 1e-6 && mm >= 1.0 && mm < u64::MAX as f64,
                "row {row_number}: length {metres} m is not a whole number of millimetres; a link's LENGTH_MM is exact"
            );
            Some(mm.round() as u64)
        } else {
            None
        };
        let medium_cell = medium_column.map(&cell).filter(|text| !text.is_empty());
        let row = Row {
            row_number,
            cable_id: cell(cable_id),
            a_device: cell(a_device),
            a_label: cell(a_port),
            b_device: cell(b_device),
            b_label: cell(b_port),
            connector_a: cell(connector_a),
            connector_b: cell(connector_b),
            strands: cell(strands)
                .parse()
                .with_context(|| format!("row {row_number}: strands"))?,
            length_mm,
            medium: medium_cell
                .or_else(|| medium.map(str::to_string))
                .map(|text| text.to_lowercase())
                .with_context(|| format!("row {row_number}: no medium"))?,
            modes: Vec::new(),
        };
        for (device, rack, u) in [
            (&row.a_device, named("a_rack"), named("a_u")),
            (&row.b_device, named("b_rack"), named("b_u")),
        ] {
            let rack = rack.map(&cell).unwrap_or_default();
            let u = u.map(&cell).unwrap_or_default();
            if !rack.is_empty() || !u.is_empty() {
                placement
                    .seen
                    .entry(device.clone())
                    .or_default()
                    .insert((rack, u));
            }
        }
        rows.push(row);
    }
    Ok((rows, placement))
}

// ---------------------------------------------------------------------------------------------
// Names

fn sanitize(name: &str) -> String {
    let text: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = text.trim_matches('_');
    if trimmed.is_empty() {
        "x".to_string()
    } else {
        trimmed.to_string()
    }
}

/// `base`, or `base_2`, `base_3` ... when taken; the set records the choice.
fn unique(base: String, taken: &mut BTreeSet<String>) -> String {
    let mut candidate = base.clone();
    let mut n = 2;
    while !taken.insert(candidate.clone()) {
        candidate = format!("{base}_{n}");
        n += 1;
    }
    candidate
}

fn verilog_name(name: &str) -> Result<String> {
    ensure!(
        !name.is_empty() && !name.chars().any(|c| c.is_whitespace() || c.is_control()),
        "name {name:?} cannot be a Verilog instance name: it has whitespace or control characters"
    );
    Ok(format!("\\{name} "))
}

// ---------------------------------------------------------------------------------------------

/// A mode: its id and its definition as the specification writes it.
type Mode = (String, Value);

/// The mode of a link whose ends are both stand-ins: a placeholder, never a measured fact.
fn placeholder_mode() -> Mode {
    (
        "unresolved".to_string(),
        json!({"id": "unresolved", "protocol": "ethernet"}),
    )
}

/// The modes of the bound end of a link, if the end's device is bound.
fn end_modes(bindings: &Bindings, device: &str, label: &str) -> Result<Option<Vec<Mode>>> {
    let Some(id) = bindings.devices.get(device) else {
        return Ok(None);
    };
    let spec = &bindings.specs[id];
    let terminal = spec.terminal(device, label).map_err(anyhow::Error::msg)?;
    let ids = spec
        .terminal_modes
        .get(&terminal)
        .with_context(|| format!("specification {id} has no terminal {terminal}"))?;
    ids.iter()
        .map(|mode| {
            Ok((
                mode.clone(),
                spec.modes
                    .get(mode)
                    .cloned()
                    .with_context(|| format!("specification {id} has no mode {mode}"))?,
            ))
        })
        .collect::<Result<Vec<_>>>()
        .map(Some)
}

/// A link's modes: a link must share a mode with both ends, so an end bound to a specification
/// gives its modes to the link and to a stand-in peer; a link between two stand-ins gets the
/// placeholder. The adopted modes are marked stand-ins in the stubs.
fn link_modes(row: &Row, bindings: &Bindings) -> Result<Vec<Mode>> {
    let a = end_modes(bindings, &row.a_device, &row.a_label)?;
    let b = end_modes(bindings, &row.b_device, &row.b_label)?;
    Ok(a.or(b).unwrap_or_else(|| vec![placeholder_mode()]))
}

/// One kind of cable the sheet names: the connector of each end, strand count, medium and the
/// modes its ends share.
type CableKey = (String, String, u16, String, String, bool);

struct CableKind {
    spec_id: String,
    module: String,
    modes: Vec<Mode>,
}

type CableKinds = BTreeMap<CableKey, CableKind>;

fn cable_key(row: &Row) -> CableKey {
    (
        row.connector_a.clone(),
        row.connector_b.clone(),
        row.strands,
        row.medium.clone(),
        serde_json::to_string(&row.modes).expect("modes serialize"),
        row.length_mm.is_some(),
    )
}

/// One port of a stand-in stub.
struct PortOut {
    connector: String,
    modes: Vec<Mode>,
}

/// What one device becomes.
struct DeviceOut {
    name: String,
    class: Option<DeviceClass>,
    class_source: &'static str,
    /// Bound specification id, else the stub's.
    spec_id: String,
    module: String,
    bound: Option<String>,
    /// Stub terminals in interface order: label, connector.
    ports: BTreeMap<String, PortOut>,
}

pub(crate) fn run(args: BootstrapArgs) -> Result<()> {
    ensure!(
        args.import.panels.is_none(),
        "--panels is not supported by init --from-cutsheet yet: panel devices are not bootstrapped (RT-ARCH-813 follow-up); gather and diff take it"
    );
    for file in OUTPUT_FILES {
        let path = args.out_dir.join(file);
        ensure!(
            !path.exists(),
            "{} already exists; computwin init never overwrites. Pick an empty directory",
            path.display()
        );
    }
    let bytes = std::fs::read(&args.sheet)
        .with_context(|| format!("failed to open cut-sheet CSV {}", args.sheet.display()))?;
    let sheet_name = args
        .sheet
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "cut sheet".into());
    let sheet_digest = format!("{:x}", Sha256::digest(&bytes));
    let bindings = match &args.bind {
        Some(path) => load_bindings(path, &args.out_dir)?,
        None => Bindings::default(),
    };

    // Device classes: the author's --devices file and bound specifications, nothing else.
    let mut classes: BTreeMap<String, (DeviceClass, &'static str)> = BTreeMap::new();
    if let Some(path) = &args.devices {
        let document: Value = serde_json::from_str(
            &std::fs::read_to_string(path)
                .with_context(|| format!("failed to read --devices {}", path.display()))?,
        )
        .with_context(|| format!("--devices {} is not JSON", path.display()))?;
        ensure!(
            document.get("format").and_then(Value::as_str) == Some(CUTSHEET_DEVICES_FORMAT),
            "device metadata requires format {CUTSHEET_DEVICES_FORMAT}"
        );
        for entry in document
            .get("devices")
            .and_then(Value::as_array)
            .context("device metadata needs a `devices` list")?
        {
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let kind = match entry.get("type").and_then(Value::as_str) {
                Some("compute") => "compute",
                Some("switch") => "switch",
                Some("patch_panel" | "panel") => bail!(
                    "device {name} is a patch panel; panel devices are not bootstrapped yet (RT-ARCH-813 follow-up)"
                ),
                other => bail!("device metadata {name} has unknown type {other:?}"),
            };
            classes.insert(
                name.to_string(),
                (
                    DeviceClass {
                        kind,
                        tier: entry
                            .get("tier")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        height_u: entry
                            .get("height_u")
                            .and_then(Value::as_u64)
                            .and_then(|height| u32::try_from(height).ok()),
                    },
                    "--devices",
                ),
            );
        }
    }
    let mut bound_classes: BTreeMap<String, DeviceClass> = BTreeMap::new();
    for (device, spec_id) in &bindings.devices {
        let class = bindings.specs[spec_id].class()?;
        if let Some((given, _)) = classes.get(device) {
            ensure!(
                given.kind == class.kind && given.tier == class.tier,
                "device {device}: --devices says {} {:?} but {spec_id} is a {} {:?}",
                given.kind,
                given.tier,
                class.kind,
                class.tier
            );
        }
        bound_classes.insert(device.clone(), class.clone());
        classes.insert(device.clone(), (class, "--bind"));
    }
    for (device, (class, _)) in &classes {
        if let Some(tier) = &class.tier {
            ensure!(
                SWITCH_TIERS.contains(&tier.as_str()),
                "device {device}: tier {tier:?} is not one a specification can state ({})",
                SWITCH_TIERS.join(", ")
            );
        }
    }

    // Port cells to model port paths, through each device's specification.
    let mut resolve = |device: &str, label: &str| -> Result<ResolvedPort, String> {
        let terminal = match bindings.devices.get(device) {
            Some(spec_id) => bindings.specs[spec_id].terminal(device, label)?,
            None => label.to_string(),
        };
        Ok(ResolvedPort {
            path: port_path(device, &terminal),
        })
    };
    let mut csv = csv::Reader::from_reader(bytes.as_slice());
    let mapping = fabric_model::FieldMapping::default();
    let fields: BTreeSet<_> = csv
        .headers()?
        .iter()
        .map(|name| mapping.resolve(name))
        .collect();
    if fields.contains("connector_type") {
        bail!("{}", fabric_model::cutsheet::CUT_SHEET_ONE_CONNECTOR);
    }
    let missing = [
        "cable_id",
        "a_device",
        "a_port",
        "b_device",
        "b_port",
        "connector_a",
        "connector_b",
        "strands",
        "medium",
    ]
    .into_iter()
    .filter(|name| !(fields.contains(*name) || (*name == "medium" && args.medium.is_some())))
    .collect::<Vec<_>>();
    ensure!(missing.is_empty(), "Missing cut-sheet columns: {}. Use --medium for a common medium. See computwin init --help for a CSV header and device roles.", missing.join(", "));
    let qualified = qualify_ports(&bytes, &args.import, &mut resolve)?;
    for device in &qualified.devices {
        verilog_name(device)?;
    }

    // Columns the model has no field for are consumed here; any other must be ignored by name.
    let consumed_columns = consumed_columns(&bytes, &args.ignored_columns)?;
    let mut ignored_columns = args.ignored_columns.clone();
    ignored_columns.extend(consumed_columns.iter().cloned());

    let (metadata, absent) = device_metadata_file(
        args.devices.as_deref(),
        &qualified.devices,
        &bound_classes,
        true,
        true,
    )?;
    let options = CutSheetOptions {
        name: args.name.clone(),
        device_metadata: metadata.as_ref().map(|file| file.path().to_path_buf()),
        medium: args.medium,
        ignored_columns,
        ..Default::default()
    };
    let imported =
        crate::cmd::import_cutsheet_from(qualified.csv.as_slice(), options, &args.import)
            .map_err(|error| anyhow::anyhow!("{}", qualified.restore_labels(&format!("{error:#}"))))
            .context("Failed to parse cut-sheet")?;
    let medium_text = args.medium.map(|medium| medium_str(medium).to_string());
    let (mut rows, placement) = read_rows(&bytes, &args.import, medium_text.as_deref())?;
    for row in &mut rows {
        row.modes =
            link_modes(row, &bindings).with_context(|| format!("row {}", row.row_number))?;
    }
    ensure!(
        rows.len() == imported.import.rows_gathered,
        "internal error: the bootstrap kept {} rows but the reader gathered {}",
        rows.len(),
        imported.import.rows_gathered
    );

    // Devices, ports and links.
    let mut taken_specs = BTreeSet::new();
    let mut taken_modules = BTreeSet::new();
    let mut devices: BTreeMap<String, DeviceOut> = BTreeMap::new();
    for name in &qualified.devices {
        let class = classes.get(name).cloned();
        let (spec_id, module, bound) = match bindings.devices.get(name) {
            Some(id) => (id.clone(), String::new(), Some(id.clone())),
            None => (
                format!(
                    "bootstrap.stub.{}.v1",
                    unique(sanitize(name), &mut taken_specs)
                ),
                String::new(),
                None,
            ),
        };
        let module = if bound.is_some() {
            module
        } else {
            unique(format!("bs_{}", sanitize(name)), &mut taken_modules)
        };
        devices.insert(
            name.clone(),
            DeviceOut {
                name: name.clone(),
                class_source: class.as_ref().map_or("unresolved", |(_, source)| source),
                class: class.map(|(class, _)| class),
                spec_id,
                module,
                bound,
                ports: BTreeMap::new(),
            },
        );
    }
    for row in &rows {
        for (device, label, connector) in [
            (&row.a_device, &row.a_label, &row.connector_a),
            (&row.b_device, &row.b_label, &row.connector_b),
        ] {
            let out = devices.get_mut(device).context("device not discovered")?;
            if out.bound.is_none() {
                out.ports.insert(
                    label.clone(),
                    PortOut {
                        connector: connector.clone(),
                        modes: row.modes.clone(),
                    },
                );
            }
        }
    }

    // Cable stubs: one per distinct connector, strand count and medium the sheet states.
    let catalog = fabric_model::breakout::default_connector_catalog();
    let mut cable_kinds: CableKinds = BTreeMap::new();
    for row in &rows {
        for (column, connector) in [
            ("connector_a", &row.connector_a),
            ("connector_b", &row.connector_b),
        ] {
            ensure!(
                catalog.contains_key(connector),
                "row {}: {column} {:?} is not in the connector catalog ({})",
                row.row_number,
                connector,
                catalog.keys().cloned().collect::<Vec<_>>().join(", ")
            );
        }
        let key = cable_key(row);
        if !cable_kinds.contains_key(&key) {
            let mode_ids: Vec<String> = row.modes.iter().map(|(id, _)| sanitize(id)).collect();
            // A cable whose ends are equal keeps the name it always had; a cord with two
            // different ends names both.
            let connectors = if row.connector_a == row.connector_b {
                sanitize(&row.connector_a)
            } else {
                format!(
                    "{}_to_{}",
                    sanitize(&row.connector_a),
                    sanitize(&row.connector_b)
                )
            };
            let base = format!(
                "{}.{}.{}.{}",
                row.medium,
                connectors,
                row.strands,
                mode_ids.join("_")
            );
            let spec_id = format!(
                "bootstrap.cable.{}.v1",
                unique(base.clone(), &mut taken_specs)
            );
            let module = unique(
                format!("bs_cable_{}", base.replace('.', "_")),
                &mut taken_modules,
            );
            cable_kinds.insert(
                key,
                CableKind {
                    spec_id,
                    module,
                    modes: row.modes.clone(),
                },
            );
        }
    }
    let mut instance_names: BTreeSet<String> = devices.keys().cloned().collect();
    for row in &rows {
        ensure!(
            instance_names.insert(row.cable_id.clone()),
            "row {}: cable_id {:?} is also a device name or an earlier cable id; instance names must be unique",
            row.row_number,
            row.cable_id
        );
        verilog_name(&row.cable_id)?;
    }

    let specs_json = render_specifications(
        &devices,
        &cable_kinds,
        &bindings,
        &sheet_name,
        &sheet_digest,
    )?;
    let design_v = render_design(&devices, &cable_kinds, &bindings, &rows, &sheet_name)?;
    let mut spec_entries: Vec<String> = vec!["specifications.json".into()];
    for spec in bindings.specs.values() {
        if !spec_entries.contains(&spec.manifest_entry)
            && devices
                .values()
                .any(|d| d.bound.as_deref() == Some(&spec.id))
        {
            spec_entries.push(spec.manifest_entry.clone());
        }
    }
    let manifest = json!({
        "format": fabric_verilog::project::MANIFEST_FORMAT,
        "top": "design",
        "sources": ["design.v"],
        "library_dirs": [],
        "specifications": spec_entries,
        "constraints": ["constraints.tcl"],
    });
    let constraints = render_constraints(&placement, &devices);
    let todo = render_todo(&Todo {
        sheet_name: &sheet_name,
        sheet_digest: &sheet_digest,
        args: &args,
        devices: &devices,
        rows: &rows,
        cable_kinds: &cable_kinds,
        placement: &placement,
        consumed_columns: &consumed_columns,
        absent_from_sheet: &absent,
        imported: &imported,
        bindings: &bindings,
    });

    std::fs::create_dir_all(&args.out_dir)
        .with_context(|| format!("cannot create {}", args.out_dir.display()))?;
    for (file, text) in [
        (
            "design.json",
            format!("{}\n", serde_json::to_string_pretty(&manifest)?),
        ),
        ("design.v", design_v),
        ("specifications.json", specs_json),
        ("constraints.tcl", constraints),
        ("TODO.md", todo),
    ] {
        std::fs::write(args.out_dir.join(file), text)
            .with_context(|| format!("cannot write {}", args.out_dir.join(file).display()))?;
    }

    let stubs = devices.values().filter(|d| d.bound.is_none()).count();
    let unresolved = devices.values().filter(|d| d.class.is_none()).count();
    println!(
        "Wrote design.json, design.v, specifications.json, constraints.tcl and TODO.md to {}.",
        args.out_dir.display()
    );
    for line in &imported.disposition_lines {
        println!("  {}: {line}", args.sheet.display());
    }
    println!(
        "  {} devices ({} bound to vendor specifications, {} stand-in stubs, {} with no class), {} cables",
        devices.len(),
        devices.len() - stubs,
        stubs,
        unresolved,
        rows.len()
    );
    if unresolved > 0 {
        println!("Device roles missing. The placeholder computers can cause misleading reachability failures. Specify each compute or switch role with --devices devices.json in a new import. See computwin init --help.");
    }
    let unmeasured = rows.iter().filter(|r| r.length_mm.is_none()).count();
    if unmeasured > 0 {
        println!(
            "{unmeasured} cable(s) with unknown length. Check stock and reach before ordering."
        );
    }
    println!("A checked build verifies connectivity in the current design. Before maintenance, test each switch separately with computwin simulate GRAPH --fail-scope SWITCH --json. Require survivors.complete and inspect cut_off and degraded.");
    println!(
        "design.v is now the source; nothing re-imports over your edits. TODO.md lists what the sheet could not say.\n\nNext:\n  computwin validate {}\n  {}",
        args.out_dir.join("design.v").display(),
        diff_command(&args)
    );
    Ok(())
}

/// The `diff` command that compares the design with its own sheet.
fn shell_arg(text: &str) -> String {
    if !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./:=,@%+-".contains(c))
    {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

fn diff_command(args: &BootstrapArgs) -> String {
    let mut command = format!(
        "computwin diff {} {} --local-port-names --wiring-only",
        shell_arg(&args.out_dir.join("design.v").display().to_string()),
        shell_arg(&args.sheet.display().to_string())
    );
    if let Some(devices) = &args.devices {
        let _ = write!(
            command,
            " --devices {}",
            shell_arg(&devices.display().to_string())
        );
    }
    if let Some(medium) = args.medium {
        let _ = write!(command, " --medium {}", medium_str(medium));
    }
    if let Some(policy) = args.import.decommissioned {
        let _ = write!(command, " --decommissioned {}", policy.as_str());
    }
    if let Some(policy) = args.import.planned {
        let _ = write!(command, " --planned {}", policy.as_str());
    }
    if !args.ignored_columns.is_empty() {
        let _ = write!(
            command,
            " --ignore-column {}",
            shell_arg(&args.ignored_columns.join(","))
        );
    }
    command
}

// ---------------------------------------------------------------------------------------------
// Rendering

fn source_evidence(title: String, sheet_name: &str, digest: &str) -> Value {
    json!({
        "title": title,
        "reference": sheet_name,
        "revision": format!("sha256:{digest}"),
    })
}

fn interface(terminals: &[String]) -> Value {
    json!({
        "direction": "inout",
        "granularity": "link",
        "binding": {"kind": "fixed", "terminals": terminals},
        "required": false,
    })
}

fn render_specifications(
    devices: &BTreeMap<String, DeviceOut>,
    cable_kinds: &CableKinds,
    _bindings: &Bindings,
    sheet_name: &str,
    digest: &str,
) -> Result<String> {
    let mut components = Vec::new();
    for device in devices.values().filter(|d| d.bound.is_none()) {
        let terminals: Vec<String> = device.ports.keys().cloned().collect();
        let mut modes: BTreeMap<String, Value> = BTreeMap::new();
        for port in device.ports.values() {
            for (id, definition) in &port.modes {
                if let Some(previous) = modes.insert(id.clone(), definition.clone()) {
                    ensure!(
                        previous == *definition,
                        "device {} has two different modes named {id}",
                        device.name
                    );
                }
            }
        }
        let kind = device.class.as_ref().map_or("computer", |class| {
            if class.kind == "switch" {
                "switch"
            } else {
                "computer"
            }
        });
        let mut component = json!({
            "id": device.spec_id,
            "revision": "1",
            "kind": kind,
            "source": source_evidence(
                format!("Stand-in stub for cut-sheet device {} (RT-ARCH-813 bootstrap; not a vendor specification)", device.name),
                sheet_name,
                digest,
            ),
            "interfaces": {"p": interface(&terminals)},
            "terminals": device.ports.iter().enumerate().map(|(index, (label, port))| json!({
                "id": label,
                "modes": port.modes.iter().map(|(id, _)| id).collect::<Vec<_>>(),
                "logical_index": index,
                "connector": port.connector,
            })).collect::<Vec<_>>(),
            "modes": modes.values().collect::<Vec<_>>(),
            "stand_ins": [{
                "fact": "",
                "actual": "the device named in the cut sheet; its real specification is not known here",
                "reason": "bootstrapped from a cut sheet, which gives no class, port set, protocol, rate or size (RT-ARCH-813)",
            }],
        });
        if let Some(class) = &device.class {
            if let Some(tier) = &class.tier {
                component["switch_tier"] = json!(tier);
            }
            if let Some(height) = class.height_u {
                component["facts"] =
                    json!({"rack_units": {"value": {"literal": height}, "unit": "rack_units"}});
            }
        }
        components.push(component);
    }
    for ((connector_a, connector_b, strands, medium, _, measured), kind) in cable_kinds {
        let spec_id = &kind.spec_id;
        let mode_ids: Vec<&String> = kind.modes.iter().map(|(id, _)| id).collect();
        let connector = if connector_a == connector_b {
            connector_a.clone()
        } else {
            format!("{connector_a} to {connector_b}")
        };
        let mut cable = json!({
            "medium": medium,
            "positions": {"literal": strands},
        });
        if medium == "fiber" {
            cable["fiber_strands"] = json!({"literal": strands});
        }
        // Contact positions alone do not establish a copper lane count.
        let length = if *measured {
            json!({"parameter": "LENGTH_MM"})
        } else {
            json!({"unknown": fabric_model::cutsheet::SURVEY_LENGTH_UNKNOWN})
        };
        components.push(json!({
            "id": spec_id,
            "revision": "1",
            "kind": "cable",
            "source": source_evidence(
                format!("Stand-in stub for the {strands}-position {connector} {medium} cables of the cut sheet (RT-ARCH-813 bootstrap; not a vendor part)"),
                sheet_name,
                digest,
            ),
            "interfaces": {"a": interface(&["a".to_string()]), "b": interface(&["b".to_string()])},
            "terminals": [
                {"id": "a", "modes": mode_ids, "connector": connector_a},
                {"id": "b", "modes": mode_ids, "connector": connector_b},
            ],
            "modes": kind.modes.iter().map(|(_, definition)| definition).collect::<Vec<_>>(),
            "cable": cable,
            "facts": {"length": {"value": length, "unit": "millimeters"}},
            "stand_ins": kind.modes.iter().map(|(id, _)| json!({
                "fact": format!("/modes[id={id}]/protocol"),
                "actual": "the link protocol and rate are not in the cut sheet",
                "reason": "bootstrapped from a cut sheet, which gives connector, strands, medium and length only; a link between a vendor specification and a stub takes the specification's mode so it validates (RT-ARCH-813)",
            })).collect::<Vec<_>>(),
        }));
    }
    Ok(format!(
        "{}\n",
        serde_json::to_string_pretty(&json!({
            "format": "computwin.specifications.v1",
            "components": components,
        }))?
    ))
}

fn render_design(
    devices: &BTreeMap<String, DeviceOut>,
    cable_kinds: &CableKinds,
    bindings: &Bindings,
    rows: &[Row],
    sheet_name: &str,
) -> Result<String> {
    let mut v = String::new();
    let _ = writeln!(
        v,
        "// Bootstrapped from the cut sheet {sheet_name} (RT-ARCH-813): one instance per device, one link per\n\
         // cable row, flat. This file is the source now; nothing re-imports over it. Every device and\n\
         // link is a stand-in stub (specifications.json) until you bind its real specification: see TODO.md.\n\
         // A name that is not a plain identifier is written as a Verilog escaped identifier."
    );
    let mut modules_written = BTreeSet::new();
    for device in devices.values() {
        if let Some(id) = &device.bound {
            let spec = &bindings.specs[id];
            let module = format!("bs_spec_{}", sanitize(id));
            if modules_written.insert(module.clone()) {
                let ports: Vec<String> = spec
                    .interfaces
                    .iter()
                    .map(|(name, terminals)| {
                        format!("inout wire [{}:0] {name}", terminals.len() - 1)
                    })
                    .collect();
                let _ = writeln!(
                    v,
                    "\n(* blackbox, rt_spec=\"{id}\" *)\nmodule {module}({}); endmodule",
                    ports.join(", ")
                );
            }
        } else {
            let _ = writeln!(
                v,
                "\n(* blackbox, rt_spec=\"{}\" *)\nmodule {}(inout wire [{}:0] p); endmodule",
                device.spec_id,
                device.module,
                device.ports.len() - 1
            );
        }
    }
    for ((_, _, _, _, _, measured), kind) in cable_kinds {
        let parameter = if *measured {
            " #(parameter LENGTH_MM=0)"
        } else {
            ""
        };
        let _ = writeln!(
            v,
            "\n(* blackbox, rt_spec=\"{}\" *)\nmodule {}{parameter}(inout wire a, b); endmodule",
            kind.spec_id, kind.module
        );
    }
    let _ = writeln!(v, "\nmodule design;");
    // Wire name and (interface, bit) of every terminal.
    let mut attach: BTreeMap<(String, String), String> = BTreeMap::new();
    for (index, device) in devices.values().enumerate() {
        if let Some(id) = &device.bound {
            let spec = &bindings.specs[id];
            let mut connections = Vec::new();
            for (name, terminals) in &spec.interfaces {
                let wire = format!("w{index}_{}", sanitize(name));
                let _ = writeln!(
                    v,
                    "    wire [{}:0] {wire};  // {}",
                    terminals.len() - 1,
                    device.name
                );
                for (bit, terminal) in terminals.iter().enumerate() {
                    attach.insert(
                        (device.name.clone(), terminal.clone()),
                        format!("{wire}[{bit}]"),
                    );
                }
                connections.push(format!(".{name}({wire})"));
            }
            let _ = writeln!(
                v,
                "    bs_spec_{} {}({});",
                sanitize(id),
                verilog_name(&device.name)?,
                connections.join(", ")
            );
        } else {
            let wire = format!("w{index}");
            let _ = writeln!(
                v,
                "    wire [{}:0] {wire};  // {}",
                device.ports.len() - 1,
                device.name
            );
            for (bit, label) in device.ports.keys().enumerate() {
                attach.insert(
                    (device.name.clone(), label.clone()),
                    format!("{wire}[{bit}]"),
                );
            }
            let _ = writeln!(
                v,
                "    {} {}(.p({wire}));",
                device.module,
                verilog_name(&device.name)?
            );
        }
    }
    let _ = writeln!(v);
    for row in rows {
        let module = &cable_kinds[&cable_key(row)].module;
        let end = |device: &str, label: &str| -> Result<String> {
            let terminal = match bindings.devices.get(device) {
                Some(id) => bindings.specs[id]
                    .terminal(device, label)
                    .map_err(anyhow::Error::msg)?,
                None => label.to_string(),
            };
            attach
                .get(&(device.to_string(), terminal.clone()))
                .cloned()
                .with_context(|| format!("no terminal {terminal} on {device}"))
        };
        let _ = writeln!(
            v,
            "    {module}{} {}(.a({}), .b({}));  // row {}",
            row.length_mm
                .map(|mm| format!(" #(.LENGTH_MM({mm}))"))
                .unwrap_or_default(),
            verilog_name(&row.cable_id)?,
            end(&row.a_device, &row.a_label)?,
            end(&row.b_device, &row.b_label)?,
            row.row_number
        );
    }
    let _ = writeln!(v, "endmodule");
    Ok(v)
}

fn render_constraints(placement: &Placement, devices: &BTreeMap<String, DeviceOut>) -> String {
    let mut text = String::from(
        "# Constraints for the bootstrapped design (RT-ARCH-813).\n\
         #\n\
         # The cut sheet's location columns named a rack and U for these devices. They are recorded\n\
         # here as notes, not applied: RT_RACK_U needs an explicit rack ancestor, a rack needs a\n\
         # specification (its U count and geometry), and the sheet gives none. When you model the\n\
         # racks, move each device into its rack module and turn its line into\n\
         #   set_property RT_RACK_U <u> [get_cells <rack>/<device>]\n",
    );
    let mut any = false;
    for name in devices.keys() {
        if let Some(seen) = placement.seen.get(name) {
            for (rack, u) in seen {
                any = true;
                let _ = writeln!(
                    text,
                    "# placement: {name} rack={} u={}",
                    or_blank(rack),
                    or_blank(u)
                );
            }
        }
    }
    if !any {
        text.push_str("# (the sheet has no rack or U columns)\n");
    }
    text
}

fn or_blank(text: &str) -> &str {
    if text.is_empty() {
        "-"
    } else {
        text
    }
}

struct Todo<'a> {
    sheet_name: &'a str,
    sheet_digest: &'a str,
    args: &'a BootstrapArgs,
    devices: &'a BTreeMap<String, DeviceOut>,
    rows: &'a [Row],
    cable_kinds: &'a CableKinds,
    placement: &'a Placement,
    consumed_columns: &'a [String],
    absent_from_sheet: &'a [String],
    imported: &'a crate::cmd::ImportedCutSheet,
    bindings: &'a Bindings,
}

fn render_todo(todo: &Todo) -> String {
    let mut t = String::new();
    let stubs: Vec<&DeviceOut> = todo
        .devices
        .values()
        .filter(|d| d.bound.is_none())
        .collect();
    let bound: Vec<&DeviceOut> = todo
        .devices
        .values()
        .filter(|d| d.bound.is_some())
        .collect();
    let _ = writeln!(
        t,
        "# To do: finish the design bootstrapped from {}\n\n\
         Source: `{}` (sha256 {}).\n\
         `design.v` is the source now; nothing re-imports over your edits. Check any edit against the\n\
         sheet, which must report no differences in wiring:\n\n    {}\n",
        todo.sheet_name,
        todo.sheet_name,
        &todo.sheet_digest[..12],
        diff_command(todo.args)
    );

    let _ = writeln!(t, "## What the sheet accounted for\n");
    let _ = writeln!(
        t,
        "- {} devices: {} bound to vendor specifications, {} stand-in stubs, {} with no class",
        todo.devices.len(),
        bound.len(),
        stubs.len(),
        todo.devices.values().filter(|d| d.class.is_none()).count()
    );
    let _ = writeln!(
        t,
        "- {} cables, using {} stand-in cable stubs",
        todo.rows.len(),
        todo.cable_kinds.len()
    );
    for line in &todo.imported.disposition_lines {
        let _ = writeln!(t, "- {line}");
    }
    if !todo.consumed_columns.is_empty() {
        let _ = writeln!(
            t,
            "- location and label columns consumed without a model field: {}",
            todo.consumed_columns.join(", ")
        );
    }

    let _ = writeln!(
        t,
        "\n## 1. Stand-in specifications to fill from data sheets\n"
    );
    let _ = writeln!(
        t,
        "Each stub in `specifications.json` is marked a stand-in. Replace it with the vendor's specification\n\
         (revision, URL and retrieval date recorded), bind its module with `rt_spec`, and keep only the ports\n\
         the real part has.\n"
    );
    for device in &stubs {
        let class = match &device.class {
            Some(class) => format!(
                "{}{} from {}",
                class.kind,
                class
                    .tier
                    .as_ref()
                    .map_or(String::new(), |tier| format!(" (tier {tier})")),
                device.class_source
            ),
            None if todo.args.devices.is_some() => {
                "class unresolved: the device is not in the --devices file".to_string()
            }
            None => "class unresolved".to_string(),
        };
        let _ = writeln!(
            t,
            "- [ ] `{}` -> stub `{}` ({class}; ports used by cables: {}): vendor specification, full port set, connector cages, modes and rates, size",
            device.name,
            device.spec_id,
            device.ports.len()
        );
    }
    for ((connector_a, connector_b, strands, medium, _, _), kind) in todo.cable_kinds {
        let spec_id = &kind.spec_id;
        let connector = if connector_a == connector_b {
            connector_a.clone()
        } else {
            format!("{connector_a} to {connector_b}")
        };
        let _ = writeln!(
            t,
            "- [ ] cable stub `{spec_id}` ({connector}, {strands} positions, {medium}): part numbers, optics, protocol and rate"
        );
    }
    for device in &bound {
        let spec = &todo.bindings.specs[device.bound.as_ref().unwrap()];
        let _ = writeln!(
            t,
            "- bound: `{}` uses vendor specification `{}` (kind {}); nothing to fill",
            device.name, spec.id, spec.kind
        );
    }

    let _ = writeln!(t, "\n## 2. Devices whose class is unresolved\n");
    let unresolved: Vec<&&DeviceOut> = stubs.iter().filter(|d| d.class.is_none()).collect();
    if unresolved.is_empty() {
        let _ = writeln!(
            t,
            "None: every device has a class from --devices or a bound specification."
        );
    } else {
        let _ = writeln!(
            t,
            "The stub of each is declared a `computer` only so it can carry ports; that is a placeholder, not a\n\
             claim. Until the class is known, `validate` treats each as a computer, so reachability findings\n\
             between them come from the placeholder, not from a wiring fault. Name no class from a device's\n\
             name: give it in a `--devices` file or bind its specification.\n"
        );
        for device in unresolved {
            let _ = writeln!(t, "- [ ] `{}`", device.name);
        }
    }

    let _ = writeln!(
        t,
        "\n## 3. Ports not resolved against faceplate numbering\n"
    );
    let _ = writeln!(
        t,
        "A stub keeps the sheet's port name as its terminal name. When you bind the real specification, map\n\
         each name to a terminal (a specification with `faceplate_numbering` resolves labels exactly).\n"
    );
    for device in &stubs {
        let labels: Vec<&str> = device.ports.keys().map(String::as_str).collect();
        let _ = writeln!(
            t,
            "- [ ] `{}` (ports: {}): {}",
            device.name,
            labels.len(),
            labels.join(", ")
        );
    }
    if stubs.is_empty() {
        let _ = writeln!(
            t,
            "None: every device is bound to a specification with faceplate numbering."
        );
    }

    let _ = writeln!(t, "\n## 4. What a cable sheet never carries\n");
    for line in [
        "Power: feeds, PDUs, outlets and circuits, and each device's power draw",
        "Management: out-of-band and console networks, and the devices that serve them",
        "Planes and contracts: which links form which plane, and the isolation and resilience contract of each (RT-ARCH-742)",
        "Containment: racks, rows, halls and their specifications; device and rack dimensions",
        "Cable parts: part numbers, optics and lane mapping; the protocol and rate of every link",
    ] {
        let _ = writeln!(t, "- [ ] {line}");
    }

    let _ = writeln!(t, "\n## 5. Placement from the location columns\n");
    if todo.placement.seen.is_empty() {
        let _ = writeln!(t, "The sheet has no rack or U columns.");
    } else {
        let _ = writeln!(
            t,
            "Recorded in `constraints.tcl` as notes; apply them once the racks are modeled.\n"
        );
        let _ = writeln!(t, "| device | rack | U |\n| --- | --- | --- |");
        for (device, seen) in &todo.placement.seen {
            for (rack, u) in seen {
                let _ = writeln!(t, "| {device} | {} | {} |", or_blank(rack), or_blank(u));
            }
        }
        for (device, seen) in &todo.placement.seen {
            if seen.len() > 1 {
                let _ = writeln!(t, "\n- [ ] `{device}` has {} different rack/U values in the sheet; decide which is right", seen.len());
            }
        }
    }

    if !todo.absent_from_sheet.is_empty() {
        let _ = writeln!(t, "\n## 6. Device-list entries the sheet never uses\n");
        for name in todo.absent_from_sheet {
            let _ = writeln!(
                t,
                "- [ ] `{name}` is in the --devices file but no kept row names it"
            );
        }
    }
    t
}
