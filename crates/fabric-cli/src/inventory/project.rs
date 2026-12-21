//! Attach accepted observations to the actual compiled cells and scalar pins.
//! A user can rename an instance. Resolve it by its specification reference,
//! never by guessing its original generated name.
use super::{
    render::{endpoints, missing, symbol},
    review::{Object, Record},
    RECORD,
};
use anyhow::{ensure, Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

struct Placement {
    address: String,
    terminals: BTreeSet<String>,
    optional_nics: BTreeSet<String>,
}

// A generated inventory interface has one scalar HDL pin. Follow its compiled
// net through any subsequently authored hierarchy to a physical connection.
// wire_run uses one row per contiguous span. Do not expand the entire design.
fn connected(db: &Connection, top: &str, cell: &str, pin: &str) -> Result<bool> {
    Ok(db.prepare_cached("
      WITH RECURSIVE nets(owner,net) AS (
        SELECT owner,net FROM wire_run
          WHERE owner=?1 AND cell=?2 AND pin=?3 AND step=0
        UNION
        SELECT c.child, inside.net +
            CASE WHEN inside.step=0 THEN 0
                 ELSE (w.first + w.step*(n.net-w.net) - inside.first) / inside.step END
          FROM nets n
          JOIN wire_run w ON w.owner=n.owner AND n.net>=w.net AND n.net<w.net+w.width
          JOIN cell c ON c.owner=n.owner AND c.name=w.cell
          JOIN definition d ON d.id=c.child AND d.kind='hierarchy'
          JOIN wire_run inside ON inside.owner=c.child AND inside.cell='' AND inside.pin=w.pin
         WHERE (w.step=0 AND inside.step=0)
            OR (w.step<>0 AND inside.step<>0
            AND (w.first + w.step*(n.net-w.net) - inside.first) / inside.step BETWEEN 0 AND inside.width-1)
      )
      SELECT EXISTS(SELECT 1 FROM nets n
         JOIN wire_run w ON w.owner=n.owner AND n.net>=w.net AND n.net<w.net+w.width
         JOIN cell c ON c.owner=n.owner AND c.name=w.cell
         JOIN definition d ON d.id=c.child AND d.kind='connection')")?
        .query_row([top,cell,pin],|r|r.get(0))?)
}

fn placements(db: &Connection) -> Result<BTreeMap<String, Placement>> {
    let mut placements = BTreeMap::new();
    let mut cells = db.prepare(
        "SELECT s.top,c.name,c.child,d.kind,p.bound FROM snapshot s
        JOIN cell c ON c.owner=s.top JOIN definition d ON d.id=c.child
        JOIN component p ON p.owner=c.child ORDER BY c.name",
    )?;
    let mut rows = cells.query([])?;
    let mut pins = db.prepare(
        "SELECT r.pin,p.terminal FROM wire_run r
        LEFT JOIN physical_port p ON p.owner=r.owner AND p.pin=r.pin
        WHERE r.owner=?1 AND r.cell='' AND r.step=0",
    )?;
    while let Some(row) = rows.next()? {
        let top: String = row.get(0)?;
        let name: String = row.get(1)?;
        let def: String = row.get(2)?;
        let kind: String = row.get(3)?;
        let bound: Value = serde_json::from_str(&row.get::<_, String>(4)?)?;
        let spec = &bound["specification"];
        let Some(key) = spec["source"]["reference"]
            .as_str()
            .and_then(|s| s.strip_prefix("import-record.json#"))
        else {
            continue;
        };
        let mut item = Placement {
            address: format!("{top}/{name}"),
            terminals: BTreeSet::new(),
            optional_nics: BTreeSet::new(),
        };
        let indexed: BTreeSet<_> = spec["terminals"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| !t["logical_index"].is_null())
            .filter_map(|t| t["id"].as_str())
            .collect();
        let mut terminals = pins.query([&def])?;
        while let Some(t) = terminals.next()? {
            let pin: String = t.get(0)?;
            let terminal: Option<String> = t.get(1)?;
            if kind == "computer"
                && spec["interfaces"][&pin]["required"] == false
                && terminal.as_deref().is_some_and(|p| indexed.contains(p))
                && !connected(db, &top, &name, &pin)?
            {
                item.optional_nics.insert(pin.clone());
            }
            item.terminals.insert(pin);
        }
        ensure!(
            placements.insert(key.to_owned(), item).is_none(),
            "{RECORD}#{key}: ambiguous inventory placement"
        );
    }
    Ok(placements)
}

fn port<'a>(
    placements: &'a BTreeMap<String, Placement>,
    key: &str,
    object: &Object,
) -> Result<Option<(&'a Placement, String)>> {
    let host = object
        .fields
        .get("host")
        .and_then(Value::as_str)
        .context("missing host")?;
    let pin = symbol(key);
    Ok(placements
        .get(host)
        .filter(|p| p.terminals.contains(&pin))
        .map(|p| (p, pin)))
}

pub(crate) fn project(snapshot: &Path, root: &Path) -> Result<Vec<u8>> {
    let record = Record::load(Some(&fs::read_to_string(root.join(RECORD))?))?;
    let db = Connection::open_with_flags(snapshot, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let placements = placements(&db)?;
    let mut observations = Vec::<[String; 5]>::new();
    let mut open = BTreeSet::new();
    for (key, obj) in &record.objects {
        let location = format!("{RECORD}#{key}");
        let address = if obj.kind == "interfaces" {
            let Some((host, pin)) = port(&placements, key, obj)? else {
                continue;
            };
            let address = format!("{}:{pin}", host.address);
            if host.optional_nics.contains(&pin) && obj.fields.contains_key("name") {
                open.insert(address.clone());
            }
            address
        } else if let Some(placement) = placements.get(key) {
            placement.address.clone()
        } else {
            if obj.kind == "cables" {
                let gaps = missing(obj, &record.objects)?;
                let evidence = obj
                    .evidence
                    .get("endpoints")
                    .context("missing endpoint evidence")?;
                for id in endpoints(obj)? {
                    let endpoint = record.objects.get(id).context("missing endpoint")?;
                    if let Some((host, pin)) = port(&placements, id, endpoint)? {
                        observations.push([
                            format!("{}:{pin}", host.address),
                            "reported_cable".into(),
                            json!({"id":key,"missing":gaps}).to_string(),
                            serde_json::to_string(evidence)?,
                            location.clone(),
                        ]);
                    }
                }
            }
            continue;
        };
        for field in ["name", "negotiated_bps", "supported_bps", "endpoints"] {
            if let Some(value) = obj.fields.get(field) {
                let evidence = obj
                    .evidence
                    .get(field)
                    .with_context(|| format!("missing {field} evidence for {key}"))?;
                observations.push([
                    address.clone(),
                    field.into(),
                    value.to_string(),
                    serde_json::to_string(evidence)?,
                    location.clone(),
                ]);
            }
        }
    }
    Ok(serde_json::to_vec(
        &json!({"observations":observations,"open":open}),
    )?)
}
