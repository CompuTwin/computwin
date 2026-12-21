//! Experimental relational export of a sealed physical model (`model.sqlite`).
//!
//! Opens a built graph through `TargetSession` and writes the projected entities,
//! properties, relations, evidence, and memberships as CSV tables.
//!
//! ```text
//! cargo run --release -p fabric-dev-context --example relational_export -- \
//!     <graph dir | model.sqlite> <out dir> [--limit N]
//! ```

use fabric_dev_context::{
    contract::CONTRACT_VERSION,
    entities::{entity_key, entity_label, entity_owner_path},
    generated::{RtEntityRef, RtEntityRefScope},
    input::CaptureLimits,
    native::ModelKind,
    resolve::ResolveOptions,
    service::Cancellation,
    target_session::TargetSession,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    time::Instant,
};

const NULL: &str = "\\N";

struct Csv {
    out: BufWriter<File>,
    rows: u64,
}

impl Csv {
    fn create(dir: &Path, name: &str, header: &[&str]) -> std::io::Result<Self> {
        let mut out = BufWriter::with_capacity(1 << 20, File::create(dir.join(name))?);
        writeln!(out, "{}", header.join(","))?;
        Ok(Self { out, rows: 0 })
    }
    fn row(&mut self, fields: &[Field<'_>]) -> std::io::Result<()> {
        for (i, field) in fields.iter().enumerate() {
            if i > 0 {
                self.out.write_all(b",")?;
            }
            match field {
                Field::Null => self.out.write_all(NULL.as_bytes())?,
                Field::Int(n) => write!(self.out, "{n}")?,
                Field::Text(s) => write_text(&mut self.out, s)?,
            }
        }
        self.out.write_all(b"\n")?;
        self.rows += 1;
        Ok(())
    }
}

enum Field<'a> {
    Null,
    Int(u64),
    Text(&'a str),
}

fn text_or_null(s: &Option<String>) -> Field<'_> {
    s.as_deref().map_or(Field::Null, Field::Text)
}

fn id_or_null(n: Option<u64>) -> Field<'static> {
    n.map_or(Field::Null, Field::Int)
}

fn write_text(out: &mut impl Write, s: &str) -> std::io::Result<()> {
    if s.is_empty() || s.bytes().any(|b| matches!(b, b',' | b'"' | b'\n' | b'\r')) || s == NULL {
        out.write_all(b"\"")?;
        let mut rest = s;
        while let Some(at) = rest.find('"') {
            out.write_all(rest[..at].as_bytes())?;
            out.write_all(b"\"\"")?;
            rest = &rest[at + 1..];
        }
        out.write_all(rest.as_bytes())?;
        out.write_all(b"\"")
    } else {
        out.write_all(s.as_bytes())
    }
}

fn hash128(parts: &[&str]) -> u128 {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update((part.len() as u64).to_le_bytes());
        digest.update(part.as_bytes());
    }
    let out = digest.finalize();
    u128::from_le_bytes(out[..16].try_into().unwrap())
}

fn parent_key(reference: &RtEntityRef, rack: Option<&str>) -> Option<String> {
    let rack = rack.map(|r| format!("r\0{r}"));
    match reference {
        RtEntityRef::Device { .. }
        | RtEntityRef::Panel { .. }
        | RtEntityRef::RackEquipment { .. } => rack,
        RtEntityRef::FabricPort { device_path, .. } => Some(format!("d\0{}", device_path.as_str())),
        RtEntityRef::PanelPort { panel_path, .. } => Some(format!("p\0{}", panel_path.as_str())),
        RtEntityRef::InternalComponent { owner_path, .. } => {
            Some(format!("d\0{}", owner_path.as_str()))
        }
        RtEntityRef::InternalPort {
            owner_path,
            component_id,
            ..
        } => Some(format!(
            "c\0{}\0{}",
            owner_path.as_str(),
            component_id.as_str()
        )),
        RtEntityRef::ServiceResource {
            scope: RtEntityRefScope::Internal(owner),
            ..
        } => Some(format!("d\0{}", owner.as_str())),
        _ => None,
    }
}

fn self_key(reference: &RtEntityRef) -> Option<String> {
    Some(match reference {
        RtEntityRef::Device { path } => format!("d\0{}", path.as_str()),
        RtEntityRef::Rack { path } => format!("r\0{}", path.as_str()),
        RtEntityRef::Panel { path } => format!("p\0{}", path.as_str()),
        RtEntityRef::RackEquipment { path } => format!("e\0{}", path.as_str()),
        RtEntityRef::InternalComponent {
            owner_path,
            component_id,
        } => format!("c\0{}\0{}", owner_path.as_str(), component_id.as_str()),
        _ => return None,
    })
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let model = PathBuf::from(args.next().ok_or_else(|| anyhow::anyhow!("model path"))?);
    let out_dir = PathBuf::from(args.next().ok_or_else(|| anyhow::anyhow!("out dir"))?);
    let mut limit = usize::MAX;
    let mut capture_bytes = CaptureLimits::default().max_bytes;
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| anyhow::anyhow!("{flag} needs a value"))?;
        match flag.as_str() {
            "--limit" => limit = value.parse()?,
            "--capture-bytes" => capture_bytes = value.parse()?,
            _ => anyhow::bail!("unknown flag {flag}"),
        }
    }
    std::fs::create_dir_all(&out_dir)?;
    let source = if model.is_dir() {
        ModelKind::model_in(&model)
    } else {
        model
    }
    .canonicalize()?;
    let t_total = Instant::now();
    let options = ResolveOptions {
        roots: vec![source.parent().unwrap().to_owned()],
        capture_limits: CaptureLimits {
            max_bytes: capture_bytes,
            ..CaptureLimits::default()
        },
        engine: serde_json::from_value(json!({
            "version": "relational-export",
            "build_id": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
        }))?,
    };
    let t_open = Instant::now();
    let session = TargetSession::open(&source, &options)?;
    let open_seconds = t_open.elapsed().as_secs_f64();
    eprintln!("opened in {open_seconds:.1}s");

    let handle = serde_json::to_value(session.snapshot_handle()?)?;
    let mut refs: Vec<RtEntityRef> = Vec::new();
    let mut cursor: Option<String> = None;
    while refs.len() < limit {
        let mut req = json!({
            "contract_version": CONTRACT_VERSION,
            "snapshot": handle,
            "page_size": 500,
        });
        if let Some(c) = &cursor {
            req["cursor"] = json!(c);
        }
        let reply = session.query("list", &req.to_string(), Cancellation::default())?;
        for item in reply.value()["items"].as_array().into_iter().flatten() {
            if refs.len() >= limit {
                break;
            }
            refs.push(serde_json::from_value(item["entity"].clone())?);
        }
        cursor = reply.value()["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }

    let mut parents: HashMap<String, u64> = HashMap::new();
    for (i, r) in refs.iter().enumerate() {
        if let Some(k) = self_key(r) {
            parents.insert(k, i as u64 + 1);
        }
    }

    let mut evidence_csv = Csv::create(
        &out_dir,
        "evidence.csv",
        &["id", "category", "method", "source_refs_json"],
    )?;
    let mut evidence_ids: HashMap<u128, u64> = HashMap::new();
    let mut intern = |value: &Value, csv: &mut Csv| -> std::io::Result<u64> {
        let category = value["category"].as_str().unwrap_or("");
        let method = value["method"].as_str();
        let refs_json = serde_json::to_string(&value["source_refs"]).unwrap();
        let h = hash128(&[category, method.unwrap_or("\u{0}"), &refs_json]);
        if let Some(id) = evidence_ids.get(&h) {
            return Ok(*id);
        }
        let id = evidence_ids.len() as u64 + 1;
        evidence_ids.insert(h, id);
        csv.row(&[
            Field::Int(id),
            Field::Text(category),
            method.map_or(Field::Null, Field::Text),
            Field::Text(&refs_json),
        ])?;
        Ok(id)
    };

    let mut entity_csv = Csv::create(
        &out_dir,
        "entity.csv",
        &[
            "id",
            "kind",
            "label",
            "owner_path",
            "parent_id",
            "ref_json",
            "evidence_id",
            "n_relations",
        ],
    )?;
    let mut property_csv = Csv::create(
        &out_dir,
        "property.csv",
        &[
            "entity_id",
            "name",
            "state",
            "value_json",
            "unit",
            "evidence_id",
            "extra_json",
        ],
    )?;
    let mut membership_csv =
        Csv::create(&out_dir, "membership.csv", &["domain_id", "member_path"])?;
    let mut specs: HashMap<String, String> = HashMap::new();

    for (i, reference) in refs.iter().enumerate() {
        let entity_no = i as u64 + 1;
        let req = json!({
            "contract_version": CONTRACT_VERSION,
            "snapshot": handle,
            "entity": reference,
        });
        let detail = session
            .query("inspect", &req.to_string(), Cancellation::default())?
            .value()
            .clone();
        let entity = &detail["entity"];
        let evidence_list = entity["evidence"].as_array().cloned().unwrap_or_default();
        let ids: Vec<u64> = evidence_list
            .iter()
            .map(|v| intern(v, &mut evidence_csv))
            .collect::<Result<_, _>>()?;
        let mut rack = None;
        let mut spec_text = None;
        let mut spec_sha = None;
        if let Some(map) = entity["properties"].as_object() {
            for (name, p) in map {
                if name == "specification" {
                    spec_text = p["value"].as_str().map(str::to_owned);
                    continue;
                }
                if name == "specification_sha256" {
                    spec_sha = p["value"].as_str().map(str::to_owned);
                }
                if name == "rack_id" {
                    rack = p["value"].as_str().map(str::to_owned);
                }
                let state = p["state"].as_str().unwrap_or("");
                let value_json = p.get("value").map(|v| v.to_string());
                let unit = p["unit"].as_str().map(str::to_owned);
                let ev_id = p["evidence_index"]
                    .as_u64()
                    .and_then(|idx| ids.get(idx as usize).copied());
                property_csv.row(&[
                    Field::Int(entity_no),
                    Field::Text(name),
                    Field::Text(state),
                    text_or_null(&value_json),
                    text_or_null(&unit),
                    id_or_null(ev_id),
                    Field::Null,
                ])?;
            }
        }
        if let Some(text) = spec_text {
            specs.entry(spec_sha.unwrap_or_default()).or_insert(text);
        }
        let parent = parent_key(reference, rack.as_deref())
            .and_then(|k| parents.get(&k).copied())
            .filter(|p| *p != entity_no);
        let ref_json = entity_key(reference);
        let kind = serde_json::to_value(reference)?["kind"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let label = entity_label(reference);
        let owner = entity_owner_path(reference).map(str::to_owned);
        let n_relations = entity["related_counts"]["relations"].as_u64().unwrap_or(0);
        entity_csv.row(&[
            Field::Int(entity_no),
            Field::Text(&kind),
            Field::Text(&label),
            text_or_null(&owner),
            id_or_null(parent),
            Field::Text(&ref_json),
            id_or_null(ids.first().copied()),
            Field::Int(n_relations),
        ])?;
        for m in entity["members"].as_array().into_iter().flatten() {
            if let Some(path) = m.as_str() {
                membership_csv.row(&[Field::Int(entity_no), Field::Text(path)])?;
            }
        }
    }

    let mut spec_csv = Csv::create(&out_dir, "specification.csv", &["sha256", "json"])?;
    let mut keys: Vec<_> = specs.iter().collect();
    keys.sort();
    for (sha, text) in keys {
        spec_csv.row(&[Field::Text(sha), Field::Text(text)])?;
    }

    let mut counts = serde_json::Map::new();
    for (name, csv) in [
        ("entity", &mut entity_csv),
        ("property", &mut property_csv),
        ("evidence", &mut evidence_csv),
        ("specification", &mut spec_csv),
        ("membership", &mut membership_csv),
    ] {
        csv.out.flush()?;
        let bytes = csv.out.get_ref().metadata()?.len();
        counts.insert(name.into(), json!({"rows": csv.rows, "csv_bytes": bytes}));
    }
    let summary = json!({
        "open_seconds": open_seconds,
        "total_seconds": t_total.elapsed().as_secs_f64(),
        "source": source.display().to_string(),
        "tables": counts,
    });
    std::fs::write(
        out_dir.join("export.json"),
        serde_json::to_string_pretty(&summary)?,
    )?;
    Ok(())
}
