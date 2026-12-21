//! Persist shared elaborated wiring and the compiler's installed terminal and strand maps.
use crate::build::{parts::Bound, wiring, BuildCx};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::Model;
use fabric_verilog::{
    elaborate::{Bits, Port, Run},
    specification::TerminalBinding,
};
use rusqlite::{params, Connection};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

fn range(port: &Port) -> Result<(i64, i64)> {
    if port.bits.len() == 1 && port.offset == 0 {
        Ok((0, 0))
    } else if port.upto != 0 {
        Ok((
            port.offset
                .checked_add(i64::try_from(port.bits.len())? - 1)
                .context("pin index overflow")?,
            -1,
        ))
    } else {
        Ok((port.offset, 1))
    }
}

fn check_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && !name.contains(['/', ':', '\0']),
        "unsupported path segment {name:?}"
    );
    Ok(())
}

fn check_pin_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && !name.contains('\0'),
        "unsupported pin name {name:?}"
    );
    Ok(())
}

struct Shapes<'a> {
    ids: HashMap<Vec<(i64, u32)>, i64>,
    shape: rusqlite::Statement<'a>,
    binding: rusqlite::Statement<'a>,
}

impl Shapes<'_> {
    fn bind(
        &mut self,
        owner: &str,
        cell: &str,
        pin: &str,
        port: &Port,
        bits: &Bits,
        location: &str,
    ) -> Result<()> {
        check_pin_name(pin)?;
        ensure!(
            bits.len() == port.bits.len(),
            "{location}: width mismatch {cell}:{pin}"
        );
        let (first, step) = range(port)?;
        if bits.is_empty() {
            return Ok(());
        }
        let base = match bits.runs()[0] {
            Run::Wires { first, .. } => i64::try_from(first)?,
            _ => 0,
        };
        let mut runs = Vec::new();
        let mut offset = 0i64;
        let mut least = i64::MAX;
        let mut past = i64::MIN;
        for run in bits.runs() {
            let Run::Wires { first: net, len } = run else {
                let terminal = if step == 0 {
                    pin.to_string()
                } else {
                    format!("{pin}[{}]", first + step * offset)
                };
                let context = if cell.is_empty() {
                    format!("on {terminal}")
                } else {
                    format!("binding {cell}:{terminal}")
                };
                anyhow::bail!("{location}: unsupported constant {context}");
            };
            let net = i64::try_from(*net)?;
            least = least.min(net);
            past = past.max(
                net.checked_add(i64::from(*len))
                    .context("wire range overflow")?,
            );
            runs.push((net - base, *len));
            offset += i64::from(*len);
        }
        let next = i64::try_from(self.ids.len())?;
        let shape = match self.ids.entry(runs) {
            std::collections::hash_map::Entry::Occupied(e) => *e.get(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let mut position = 0;
                for (delta, width) in e.key() {
                    self.shape.execute(params![next, position, delta, width])?;
                    position += i64::from(*width);
                }
                *e.insert(next)
            }
        };
        self.binding.execute(params![
            owner, cell, pin, shape, first, step, base, least, past
        ])?;
        Ok(())
    }
}

fn source_label<'a>(location: &'a str, documents: &HashMap<&Path, &str>) -> Result<Cow<'a, str>> {
    let Some((path, span)) = location.rsplit_once(':') else {
        return Ok(Cow::Borrowed(location));
    };
    let document = documents
        .get(Path::new(path))
        .with_context(|| format!("source location outside captured design inputs: {location}"))?;
    Ok(Cow::Owned(format!("{document}:{span}")))
}

pub(super) fn write(
    db: &Connection,
    cx: &BuildCx<'_>,
    physical: &Model,
    pools: &BTreeMap<String, BTreeMap<String, Vec<String>>>,
    documents: &HashMap<&Path, &str>,
) -> Result<()> {
    let design = cx.design();
    let mut shapes = Shapes {
        ids: HashMap::new(),
        shape: db.prepare("insert into wire_shape values(?,?,?,?)")?,
        binding: db.prepare("insert into wire_binding values(?,?,?,?,?,?,?,?,?)")?,
    };
    for key in cx.ids().keys() {
        let owner = cx.ids().name(key);
        let module = &design.modules[owner];
        let location = module
            .attributes
            .get("src")
            .and_then(|v| v.as_str())
            .unwrap_or(owner);
        let binding = cx.get::<Bound>(key)?;
        let bound = binding.as_ref().as_deref();
        let mut kind = String::from("hierarchy");
        if let Some(b) = bound {
            let spec = &b.specification;
            kind = if b.cable.is_some() || spec.internal_link.is_some() {
                "connection".into()
            } else {
                serde_json::to_value(&spec.kind)?
                    .as_str()
                    .context("invalid component kind")?
                    .to_owned()
            };
            if let Some(mode) = cx.required_cable_mode(key) {
                ensure!(
                    b.modes.contains_key(mode),
                    "unknown selected mode {mode} on {owner}"
                );
                db.prepare_cached("insert into definition_assessment values(?,?,?)")?
                    .execute(params![
                        key.0,
                        crate::model_store::physical::OPERATING_MODE,
                        serde_json::to_string(mode)?
                    ])?;
            }
            let mut pairs = Vec::new();
            if let Some(map) = cx.get::<wiring::CableMap>(key)?.as_ref() {
                pairs.extend(map.pairs.iter().copied());
            }
            if let Some(map) = cx.get::<wiring::PanelMap>(key)?.as_ref() {
                for a in &map.front {
                    pairs.push((*a, map.across(*a).context("unmapped panel terminal")?));
                }
            }
            for (ordinal, (a, b)) in pairs.into_iter().enumerate() {
                for (inlet, outlet) in [(a, b), (b, a)] {
                    db.prepare_cached("insert into transfer values(?,?,?,?)")?
                        .execute(params![
                            owner,
                            spec.terminals[inlet.0 as usize].id,
                            spec.terminals[outlet.0 as usize].id,
                            i64::try_from(ordinal)?
                        ])?;
                }
            }
        } else {
            ensure!(
                !module.attributes.contains_key("blackbox"),
                "{location}: black box needs a specification"
            );
        }
        db.prepare_cached("insert into definition values(?,?,?,?)")?
            .execute(params![
                owner,
                kind,
                bound.is_some() && module.cells.is_empty(),
                source_label(location, documents)?.as_ref()
            ])?;
        for (pin, port) in &module.ports {
            shapes.bind(owner, "", pin, port, &port.bits, location)?;
            let Some(interface) = bound.and_then(|b| b.specification.interfaces.get(pin)) else {
                continue;
            };
            let terminals = match &interface.binding {
                TerminalBinding::Fixed { terminals } => terminals,
                TerminalBinding::Pool { allowed, .. } => {
                    let installed =
                        pools.get(owner).and_then(|p| p.get(pin)).with_context(|| {
                            format!(
                                "{location}: incomplete installed port assignment on {owner}:{pin}"
                            )
                        })?;
                    ensure!(
                        installed
                            .iter()
                            .collect::<std::collections::HashSet<_>>()
                            .len()
                            == installed.len()
                            && installed.iter().all(|p| allowed.contains(p)),
                        "{location}: invalid installed ports on {owner}:{pin}"
                    );
                    installed
                }
                _ => anyhow::bail!("{location}: unresolved port binding on {owner}:{pin}"),
            };
            ensure!(
                terminals.len() == port.bits.len(),
                "{location}: incomplete installed port assignment on {owner}:{pin}"
            );
            let (first, step) = range(port)?;
            for (i, terminal) in terminals.iter().enumerate() {
                let name = if step == 0 {
                    pin.clone()
                } else {
                    format!("{pin}[{}]", first + step * i64::try_from(i)?)
                };
                db.prepare_cached("insert into physical_port values(?,?,?)")?
                    .execute(params![owner, name, terminal])?;
            }
        }
        let cells = physical
            .cells
            .get(&key)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let ordered = &design.tree.types[owner].cells;
        ensure!(
            cells.len() == ordered.len() && cells.len() == module.cells.len(),
            "{location}: physical cell order differs from elaborated cells of {owner}"
        );
        for (ordinal, (source, placed)) in ordered.iter().zip(cells).enumerate() {
            let raw_name = &source.local_name;
            let stored_name: Cow<'_, str> = if raw_name.contains(['/', ':', '\0', '%']) {
                Cow::Owned(placed.name.replace('/', "."))
            } else {
                Cow::Borrowed(raw_name.as_str())
            };
            let name = stored_name.as_ref();
            check_name(name)?;
            let cell = &module.cells[raw_name];
            let site = cell
                .attributes
                .get("src")
                .and_then(|v| v.as_str())
                .unwrap_or(location);
            let child = design
                .modules
                .get(&cell.module_type)
                .with_context(|| format!("{site}: unsupported primitive {}", cell.module_type))?;
            db.prepare_cached("insert into cell values(?,?,?,?,?,?,?,?)")?
                .execute(params![
                    owner,
                    name,
                    cell.module_type,
                    source_label(&placed.source, documents)?.as_ref(),
                    i64::try_from(ordinal)?,
                    placed.name,
                    placed.specification,
                    placed.original_module
                ])?;
            for (pin, bits) in &cell.connections {
                let port = child
                    .ports
                    .get(pin)
                    .with_context(|| format!("{site}: unknown terminal {raw_name}:{pin}"))?;
                if !bits.is_empty() {
                    shapes.bind(owner, name, pin, port, bits, site)?;
                }
            }
        }
    }
    db.execute(
        "insert into snapshot values(?,?,?)",
        params![
            crate::model_store::physical::FORMAT,
            &design.top,
            physical.components_indexed
        ],
    )?;
    Ok(())
}
