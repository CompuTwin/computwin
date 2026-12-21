//! Shared physical facts and placement identity in a checked physical snapshot.
use super::*;
use fabric_model::variants::{CellRun, ContextEdge, Variant};
use rusqlite::{params, OptionalExtension};
pub const FORMAT: &str = "computwin.physical-snapshot.v1";
pub const OPERATING_MODE: &str = "operating_mode";
mod cable_choices;
pub(crate) mod candidate;
pub mod compiler;
mod stock_choices;
pub mod writer;
pub(crate) use cable_choices::{configured_cables, verify_saved_constraints, write_cable_choices};
pub use compiler::{
    build_archive, build_archive_with, rebuild_matching, rebuild_matching_with, ArchiveHooks,
    BuiltArchive, CheckedDesign, FailedChecks, InstallationEvidence, SourceReport,
};
pub use writer::Publisher;

/// Preserve the elaborator's input order when project-relative paths cannot recover it.
pub(crate) fn write_sources(
    db: &Connection,
    sources: &[SourceArtifact],
    saved_sources: Option<(&[SourceArtifact], &[String])>,
) -> Result<()> {
    let mut table_rows: Vec<&SourceArtifact> = sources.iter().collect();
    table_rows.sort_by(|a, b| a.path.cmp(&b.path));
    let mut insert = db.prepare("insert into source_artifact values(?,?,?)")?;
    for source in table_rows {
        insert.execute(params![source.path, source.sha256, source.kind])?;
    }
    if let Some((recorded_sources, order)) = saved_sources {
        let recorded = ordered_source_artifacts(recorded_sources, order)?;
        let current = ordered_source_artifacts(sources, order)
            .context("the model was not built from these sources: captured input paths differ")?;
        ensure!(
            current == recorded,
            "the model was not built from these sources: captured input digests or roles differ"
        );
        db.execute(
            "insert into assessment values(?,?)",
            params![
                ELABORATION_INPUT_ORDER_FACT,
                serde_json::to_value(order)?.to_string()
            ],
        )?;
    } else if let Some(order) = captured_input_order(sources) {
        db.execute(
            "insert into assessment values(?,?)",
            params![ELABORATION_INPUT_ORDER_FACT, order.to_string()],
        )?;
    }
    Ok(())
}

/// Keep the declaration subset used by the engineering report bound to its authored evaluation.
pub(crate) fn write_declarations(
    db: &Connection,
    cx: &crate::build::BuildCx<'_>,
    authored: &fabric_verilog::elaborate::BlockDesign,
    evaluated: &fabric_verilog::constraints::Evaluated,
    model: &Model,
    retained: Option<&fabric_verilog::constraints::ConstraintSet>,
    sources: &[SourceArtifact],
    scoped_facts: &mut crate::term_graph::TermGraphs,
) -> Result<()> {
    use crate::build::scoped::{evaluation_capture, net_bindings};
    if evaluated.root.source_documents.is_empty() {
        return Ok(());
    }
    let planes = crate::verilog_isolation::plane_members::prepare(authored, evaluated, model)?;
    let capture = evaluation_capture::from_evaluation(
        authored,
        evaluated,
        retained,
        planes.as_ref(),
        BTreeMap::new(),
    )?;
    capture.validate(sources)?;
    net_bindings::write(cx, cx.scoped().unwrap_or(evaluated), model, scoped_facts)?;
    db.execute(
        "insert into assessment values(?,?)",
        params![evaluation_capture::FACT, serde_json::to_string(&capture)?],
    )?;
    Ok(())
}

/// Inputs to installation selection that its resolved wiring cannot reproduce.
pub(crate) fn write_choice_evidence(
    db: &Connection,
    assessments: &BTreeMap<String, Value>,
    term_facts: &crate::term_graph::TermGraphs,
) -> Result<()> {
    use crate::build::{
        fixed_routes_terms::stock, passive_requirements::stock_modes, port_pools, scoped,
    };
    let mut insert = db.prepare("insert into assessment values(?,?)")?;
    for name in [
        scoped::evaluation_capture::FACT,
        stock::FACT,
        stock_modes::FACT,
        scoped::net_bindings::installed_stock::request::FACT,
        STOCK_ALTERNATIVE_BINDINGS_FACT,
        port_pools::FACT,
        "preference_assessments",
    ] {
        if let Some(value) = assessments.get(name) {
            insert.execute(params![name, value.to_string()])?;
        }
    }
    let mut insert = db.prepare("insert into definition_assessment values(?,?,?)")?;
    for row in term_facts.rows("term_fact") {
        let [Val::Int(term), Val::Text(name), Val::Text(value)] = row.as_slice() else {
            anyhow::bail!("invalid installation definition evidence");
        };
        if matches!(
            name.as_str(),
            LINK_REQUESTS_FACT
                | scoped::net_bindings::FACT
                | scoped::net_bindings::NamedNetAncestry::FACT
        ) {
            insert.execute(params![term, name, value])?;
        }
    }
    Ok(())
}

/// Store one specification and one resolved record for each distinct binding.
pub(crate) fn write_bindings(db: &Connection, bindings: &TermBindings) -> Result<()> {
    let mut specs = db.prepare("insert into component_specification values(?,?)")?;
    for (id, value) in &bindings.specifications {
        specs.execute(params![id, value.to_string()])?;
    }
    let mut records = db.prepare("insert into component_binding values(?,?)")?;
    for (id, value) in &bindings.bindings {
        records.execute(params![id, value.to_string()])?;
    }
    let mut installed = db.prepare("insert into installed_component values(?,?)")?;
    for (term, id) in &bindings.terms {
        installed.execute(params![term.0, id])?;
    }
    Ok(())
}

pub(crate) fn write_normalized(db: &Connection, physical: &Model) -> Result<()> {
    let mut fact = db.prepare("insert into physical_fact values(?,?,?,?)")?;
    for (key, row) in &physical.rows {
        fact.execute(params![
            key.term.0,
            key.table.name(),
            key.key,
            row.to_string()
        ])?;
    }
    let mut root_fact = db.prepare("insert into design_fact values(?,?)")?;
    for (key, value) in &physical.root_facts {
        root_fact.execute(params![key, value.to_string()])?;
    }
    let mut term_row = db.prepare("insert into physical_term values(?,?,?,?,?)")?;
    for (key, term) in &physical.terms {
        let count = physical.placement_counts.get(key).copied().unwrap_or(0);
        term_row.execute(params![
            key.0,
            term.label,
            term.variant_of.map(|base| base.0),
            count.to_string(),
            term.reason
        ])?;
    }
    let mut context_row = db.prepare("insert into placement_context values(?,?,?,?,?)")?;
    let mut edge_row = db.prepare("insert into context_edge values(?,?,?,?,?,?,?)")?;
    for (term, contexts) in physical.contexts.terms.iter().enumerate() {
        for context in contexts {
            context_row.execute(params![
                context.key.term,
                context.key.ordinal,
                context.weight.to_string(),
                serde_json::to_string(&context.first)?,
                serde_json::to_string(&context.fact_texts)?,
            ])?;
            for (ordinal, edge) in context.edges.iter().enumerate() {
                edge_row.execute(params![
                    edge.parent_term,
                    edge.parent_context,
                    i64::try_from(term)?,
                    edge.cells.start,
                    edge.cells.end,
                    context.key.ordinal,
                    i64::try_from(ordinal)?
                ])?;
            }
        }
    }
    let mut variant_row = db.prepare("insert into variant values(?,?,?)")?;
    for (variant, contexts) in &physical.variant_contexts {
        let base = physical.terms[variant]
            .variant_of
            .context("missing base term for variant")?;
        for context in contexts {
            variant_row.execute(params![base.0, context, variant.0])?;
        }
    }
    let mut override_row = db.prepare("insert into fact_override values(?,?,?,?,?,?,?)")?;
    for c in &physical.context_overrides {
        override_row.execute(params![
            c.term.0,
            c.context,
            c.table.name(),
            c.key,
            c.pointer,
            c.value.to_string(),
            c.kind.label()
        ])?;
    }
    for table in Table::ALL {
        let present = physical.present.contains(table);
        let order = physical.orders.get(table).copied().map(order_name);
        if present || order.is_some() {
            db.prepare_cached("insert into collection values(?,?,?)")?
                .execute(params![table.name(), present, order])?;
        }
    }
    for (table, ranks) in &physical.ranks {
        for (placement, key, rank) in ranks {
            db.prepare_cached("insert into row_rank values(?,?,?,?)")?
                .execute(params![
                    table.name(),
                    i64::try_from(*placement)?,
                    key,
                    i64::try_from(*rank)?
                ])?;
        }
    }
    Ok(())
}

fn visit(
    db: &Connection,
    sql: &str,
    mut read: impl FnMut(&rusqlite::Row<'_>) -> Result<()>,
) -> Result<()> {
    let mut statement = db.prepare(sql)?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        read(row)?;
    }
    Ok(())
}

/// Reconstruct the normalized model for native queries from its physical snapshot.
/// Each definition and placement context is read once, regardless of its multiplicity.
pub fn read_normalized(db: &Connection) -> Result<Model> {
    let (format, root, indexed): (String, u32, bool) = db.query_row(
        "select s.format,t.id,s.components_indexed from snapshot s join physical_term t
         on t.definition=s.top and t.base is null",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    ensure!(
        format == FORMAT,
        "unsupported physical snapshot format: {format}"
    );
    let mut model = empty_model(TermKey(root), indexed);
    visit(
        db,
        "select id,definition,base,placements,reason from physical_term",
        |r| {
            let id = TermKey(r.get(0)?);
            model.terms.insert(
                id,
                Term {
                    label: r.get(1)?,
                    variant_of: r.get::<_, Option<u32>>(2)?.map(TermKey),
                    reason: r.get(4)?,
                },
            );
            model
                .placement_counts
                .insert(id, r.get::<_, String>(3)?.parse()?);
            Ok(())
        },
    )?;
    visit(
        db,
        "select p.id,c.ordinal,c.physical_name,k.id,c.specification,c.original_module,c.location
          from cell c join physical_term p on p.definition=c.owner and p.base is null
          join physical_term k on k.definition=c.child and k.base is null order by p.id,c.ordinal",
        |r| {
            let cells = model.cells.entry(TermKey(r.get(0)?)).or_default();
            ensure!(
                cells.len() == usize::try_from(r.get::<_, i64>(1)?)?,
                "missing cell ordinal"
            );
            cells.push(Cell {
                name: r.get(2)?,
                child: TermKey(r.get(3)?),
                specification: r.get(4)?,
                original_module: r.get(5)?,
                source: r.get(6)?,
            });
            Ok(())
        },
    )?;
    visit(
        db,
        "select term,collection,key,value from physical_fact",
        |r| {
            model.rows.insert(
                RowKey {
                    term: TermKey(r.get(0)?),
                    table: table_of(r.get_ref(1)?.as_str()?)?,
                    key: r.get(2)?,
                },
                serde_json::from_str(r.get_ref(3)?.as_str()?)?,
            );
            Ok(())
        },
    )?;
    visit(db, "select name,value from design_fact", |r| {
        model
            .root_facts
            .insert(r.get(0)?, serde_json::from_str(r.get_ref(1)?.as_str()?)?);
        Ok(())
    })?;
    visit(
        db,
        "select term,context from variant order by term,context",
        |r| {
            model
                .variant_contexts
                .entry(TermKey(r.get(0)?))
                .or_default()
                .push(r.get(1)?);
            Ok(())
        },
    )?;
    visit(
        db,
        "select term,ordinal,weight,first,facts from placement_context order by term,ordinal",
        |r| {
            let term: u32 = r.get(0)?;
            ensure!(
                (term as usize) < model.terms.len() && model.terms.contains_key(&TermKey(term)),
                "unknown context term {term}"
            );
            if model.contexts.terms.len() <= term as usize {
                model
                    .contexts
                    .terms
                    .resize_with(term as usize + 1, Vec::new);
            }
            let contexts = &mut model.contexts.terms[term as usize];
            let ordinal: u32 = r.get(1)?;
            ensure!(
                ordinal as usize == contexts.len(),
                "missing placement context ordinal"
            );
            let mut context = Variant::new(
                term,
                serde_json::from_str(r.get_ref(4)?.as_str()?)?,
                r.get_ref(2)?.as_str()?.parse()?,
                serde_json::from_str(r.get_ref(3)?.as_str()?)?,
                vec![],
            );
            context.key.ordinal = ordinal;
            contexts.push(context);
            Ok(())
        },
    )?;
    visit(
        db,
        "select child,context,ordinal,parent,parent_context,first,until from context_edge
          order by child,context,ordinal",
        |r| {
            let child = usize::try_from(r.get::<_, i64>(0)?)?;
            let ordinal = usize::try_from(r.get::<_, i64>(1)?)?;
            let context = model
                .contexts
                .terms
                .get_mut(child)
                .and_then(|cs| cs.get_mut(ordinal))
                .context("unknown placement context")?;
            ensure!(
                context.edges.len() == usize::try_from(r.get::<_, i64>(2)?)?,
                "missing placement context edge ordinal"
            );
            context.edges.push(ContextEdge {
                parent_term: r.get(3)?,
                parent_context: r.get(4)?,
                cells: CellRun {
                    start: r.get(5)?,
                    end: r.get(6)?,
                },
            });
            Ok(())
        },
    )?;
    visit(db, "select term,context,collection,key,pointer,kind,value from fact_override order by term,context,collection,key,pointer", |r| {
        model.context_overrides.push(ContextOverride { term: TermKey(r.get(0)?), context:r.get(1)?,
            table: table_of(r.get_ref(2)?.as_str()?)?, key: r.get(3)?, pointer: r.get(4)?,
            kind: kind_of_label(r.get_ref(5)?.as_str()?)?, value: serde_json::from_str(r.get_ref(6)?.as_str()?)? });
        Ok(())
    })?;
    visit(db, "select name,present,ordering from collection", |r| {
        let table = table_of(r.get_ref(0)?.as_str()?)?;
        if r.get::<_, bool>(1)? {
            model.present.insert(table);
        }
        if let Some(order) = r.get::<_, Option<String>>(2)? {
            model.orders.insert(table, order_of(&order)?);
        }
        Ok(())
    })?;
    visit(
        db,
        "select collection,placement,key,rank from row_rank order by collection,rank",
        |r| {
            model
                .ranks
                .entry(table_of(r.get_ref(0)?.as_str()?)?)
                .or_default()
                .push((
                    usize::try_from(r.get::<_, i64>(1)?)?,
                    r.get(2)?,
                    u64::try_from(r.get::<_, i64>(3)?)?,
                ));
            Ok(())
        },
    )?;
    Ok(model)
}

/// A verified, immutable copy of a physical model. SQLite queries read exactly the
/// bytes authenticated here, even if the published path is replaced afterwards.
pub fn open_sealed(path: &Path, seal: &Seal) -> Result<Connection> {
    Ok(capture(path, seal)?.0)
}

/// Keep the admitted bytes for export even if the published archive is replaced.
pub fn capture(path: &Path, seal: &Seal) -> Result<(Connection, ViewSnapshot)> {
    ensure!(
        seal.model_format == fabric_model::format_id::SystemModelFormat::Physical,
        "expected a physical model seal"
    );
    let mut private = tempfile::NamedTempFile::new()?;
    let (digest, permissions) = copy_model_snapshot(path, &mut private)?;
    ensure!(
        seal.sha256 == digest
            && seal.model_id == format!("sha256:{digest}")
            && seal.graph.is_none(),
        "system model integrity mismatch"
    );
    ensure!(
        seal.evidence_level == "diagnostic_only",
        "the seal evidence level differs from the model"
    );
    let db = Connection::open_with_flags(
        uri_of(private.path())?,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    db.execute_batch("PRAGMA query_only=1; PRAGMA trusted_schema=OFF;")?;
    let format: String = db.query_row("select format from snapshot", [], |row| row.get(0))?;
    ensure!(
        format == FORMAT,
        "unsupported physical snapshot format: {format}"
    );
    Ok((
        db,
        ViewSnapshot {
            file: private.into_file().into(),
            permissions,
        },
    ))
}

pub fn open_archive(directory: &Path) -> Result<(Seal, Connection)> {
    let seal = Seal::from_json(
        &std::fs::read(directory.join(SEAL_FILE)).context("read physical model integrity seal")?,
    )?;
    let db = open_sealed(&directory.join(MODEL_FILE), &seal)?;
    Ok((seal, db))
}

pub fn seal(path: &Path) -> Result<Seal> {
    let sha256 = file_sha256(path)?;
    Ok(Seal {
        model_format: fabric_model::format_id::SystemModelFormat::Physical,
        model_id: format!("sha256:{sha256}"),
        sha256,
        evidence_level: "diagnostic_only".into(),
        graph: None,
    })
}

/// Coverage of individual authored clauses, independently of the engineering report.
#[derive(Default, serde::Serialize)]
pub struct AuthoredReplay {
    pub verified_port_clauses: usize,
    pub required_proof_clauses: usize,
    pub unsupported_clauses: Vec<UnsupportedClause>,
}

#[derive(serde::Serialize)]
pub struct UnsupportedClause {
    pub owner: String,
    pub target: String,
    pub rule: String,
    pub expected: Value,
    pub sets: Vec<Value>,
    pub location: String,
}

/// Replay each directly named physical-port requirement against the saved binding.
/// A definition's binding applies to all its placements. Resolve a witness placement
/// only when reporting a violation.
pub fn replay_authored_clauses(db: &Connection) -> Result<AuthoredReplay> {
    let mut replay = AuthoredReplay::default();
    let mut clauses = db.prepare(
        "select owner,target,value,location,rule,sets from authored_clause order by rowid",
    )?;
    let mut bindings = db.prepare(include_str!(
        "../../../../physical/engine/physical_port.sql"
    ))?;
    let mut clauses = clauses.query([])?;
    while let Some(clause) = clauses.next()? {
        let owner = clause.get_ref(0)?.as_str()?;
        let target = clause.get_ref(1)?.as_str()?;
        let rule = clause.get_ref(4)?.as_str()?;
        let sets: Vec<Value> = serde_json::from_str(clause.get_ref(5)?.as_str()?)?;
        if rule == "RT_PROVE_CABLE_FAILURES" {
            replay.required_proof_clauses += 1;
            continue;
        }
        if rule != "RT_PHYSICAL_PORT" || !sets.is_empty() {
            replay.unsupported_clauses.push(UnsupportedClause {
                owner: owner.to_owned(),
                target: target.to_owned(),
                rule: rule.to_owned(),
                expected: serde_json::from_str(clause.get_ref(2)?.as_str()?)?,
                sets,
                location: clause.get(3)?,
            });
            continue;
        }
        let expected: String = serde_json::from_str(clause.get_ref(2)?.as_str()?)?;
        let (parent, pin) = target.rsplit_once('/').unwrap_or(("", target));
        let walked = if parent.is_empty() {
            Some((owner.to_owned(), String::new()))
        } else {
            let mut walk_stmt = db.prepare_cached(
                "WITH RECURSIVE
                 spelling(owner, name, child, prefix) AS (
                     SELECT owner, name, child, name FROM cell
                     UNION ALL
                     SELECT owner, name, child, physical_name FROM cell WHERE physical_name <> name
                 ),
                 walk(owner, rest, address) AS (
                     VALUES (?1, ?2, '')
                     UNION ALL
                     SELECT s.child, substr(w.rest, length(s.prefix) + 2),
                            CASE WHEN w.address = '' THEN s.name ELSE w.address || '/' || s.name END
                     FROM walk w JOIN spelling s ON s.owner = w.owner
                     WHERE w.rest <> '' AND s.prefix = (
                         SELECT p.prefix FROM spelling p
                         WHERE p.owner = w.owner AND
                             (w.rest = p.prefix OR substr(w.rest, 1, length(p.prefix) + 1) = p.prefix || '/')
                         ORDER BY length(p.prefix) DESC LIMIT 1
                     )
                 )
                 SELECT w.owner, w.address FROM walk w WHERE w.rest = ''",
            )?;
            let mut walk_rows = walk_stmt.query(params![owner, parent])?;
            let found = match walk_rows.next()? {
                Some(row) => Some((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                None => None,
            };
            ensure!(
                walk_rows.next()?.is_none(),
                "ambiguous physical placement in {owner}/{target}"
            );
            found
        };
        let (address, actual): (String, Option<String>) = match walked {
            Some((resolved_owner, resolved_addr)) => {
                if let Some((canonical_pin, net)) =
                    resolve_pin_binding(db, &resolved_owner, "", pin)?
                {
                    let mut rows = bindings.query(params![owner, parent, &canonical_pin])?;
                    let (addr, direct): (String, Option<String>) = match rows.next()? {
                        Some(row) => (row.get(0)?, row.get(1)?),
                        None => (resolved_addr, None),
                    };
                    ensure!(
                        rows.next()?.is_none(),
                        "ambiguous physical placement in {owner}/{target}"
                    );
                    if direct.is_none() {
                        if let Some((alias_addr, alias_term)) =
                            resolve_hierarchy_port_binding(db, &resolved_owner, &addr, net)?
                        {
                            (alias_addr, alias_term)
                        } else {
                            (addr, None)
                        }
                    } else {
                        (addr, direct)
                    }
                } else {
                    (resolved_addr, None)
                }
            }
            None => (parent.to_owned(), None),
        };
        if actual.as_ref() != Some(&expected) {
            let top: String = db.query_row("select top from snapshot", [], |r| r.get(0))?;
            let mut path = top.clone();
            if owner != top {
                let term = db.query_row(
                    "select id from physical_term where definition=? and base is null",
                    [owner],
                    |r| Ok(TermKey(r.get(0)?)),
                )?;
                let placement = read_normalized(db)?
                    .family_path_at(term, 0)?
                    .context("missing placement of physical-port requirement")?;
                path.push('/');
                path.push_str(&placement);
            }
            if !address.is_empty() {
                path.push('/');
                path.push_str(&address);
            }
            bail!(
                "[RT_PHYSICAL_PORT] {path}:{pin} requires {expected}, found {} ({})",
                actual.as_deref().unwrap_or("no binding"),
                clause.get_ref(3)?.as_str()?
            );
        }
        replay.verified_port_clauses += 1;
    }
    Ok(replay)
}

/// A proof for one domain cannot discharge a different authored requirement.
fn verify_proof_declarations(db: &Connection, model: &Model) -> Result<()> {
    use fabric_verilog::constraints::{ConstraintObligation, ConstraintProperty, ConstraintValue};
    let mut authored = BTreeSet::new();
    let mut query =
        db.prepare("select owner,target,value,location,sets from authored_clause where rule=?")?;
    let mut rows = query.query([ConstraintProperty::ProveCableFailures.name()])?;
    while let Some(row) = rows.next()? {
        let sets: Vec<Value> = serde_json::from_str(row.get_ref(4)?.as_str()?)?;
        ensure!(
            sets.is_empty(),
            "unsupported set in authored cable-failure proof"
        );
        authored.insert((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            serde_json::from_str::<u64>(row.get_ref(2)?.as_str()?)?,
            row.get::<_, String>(3)?,
        ));
    }
    let mut projected = BTreeSet::new();
    for (key, value) in &model.rows {
        if key.table != fabric_model::normalized::Table::DomainDecls {
            continue;
        }
        for clause in value["clauses"].as_array().into_iter().flatten() {
            if clause["property"] != "ProveCableFailures" {
                continue;
            }
            let clause: ConstraintObligation = serde_json::from_value(clause.clone())?;
            let ConstraintValue::Unsigned(budget) = clause.value else {
                bail!("invalid domain cable-failure budget");
            };
            let origin = clause
                .origins
                .first()
                .context("domain proof has no source origin")?;
            let owner = model
                .terms
                .get(&key.term)
                .context("domain proof has no owning term")?;
            projected.insert((
                owner.label.clone(),
                clause.target,
                budget,
                origin.to_string(),
            ));
        }
    }
    ensure!(
        authored == projected,
        "authored cable-failure requirements differ from the saved domain declarations"
    );
    ensure!(
        projected.is_empty() || model.present.contains(&Table::DomainDecls),
        "the model marks its required proof domains absent"
    );
    Ok(())
}

/// Load native model facts, component bindings and all recorded assessments.
pub fn load_primary(db: &Connection) -> Result<StoredModel> {
    load_with_graph_if(db, |_| false)
}

pub fn load_for_graph(db: &Connection) -> Result<StoredModel> {
    load_with_graph_if(db, |_| true)
}

/// Decide whether to resolve wiring after reading the declarations from this snapshot.
pub fn load_with_graph_if(
    db: &Connection,
    needs_graph: impl FnOnce(&StoredModel) -> bool,
) -> Result<StoredModel> {
    let (stored, declarations) = load_installed_facts(db, needs_graph)?;
    if let Some(capture) = declarations {
        verify_rack_search(&stored, &capture)?;
    }
    verify_saved_resolution(&stored)?;
    Ok(stored)
}

pub(crate) fn verify_saved_resolution(stored: &StoredModel) -> Result<()> {
    if let Some(decision) = stored.producer.get("resolution") {
        let saved = resolution_ranks::read(&serde_json::to_string(decision)?)?;
        let resolution = saved.evidence();
        let best = saved
            .canonical_index()
            .context("persisted resolution records no feasible candidate")?;
        let optimum = &resolution.candidates[best];
        let optical = stored.optical_budgets()?;
        let accepts_warnings = optical.constraints == fabric_model::optical::ConstraintMode::Warn;
        let latency = stored
            .latency_bounds()?
            .unwrap_or_else(|| fabric_model::latency::LatencyBounds::none(optical.constraints));
        let selected_warnings =
            crate::verilog_resolution::constraint_warnings_of(&optical, &latency);
        let isolation = stored.producer.get("isolation_constraints");
        let accepts_isolation = isolation.is_some();
        let selected_isolation = isolation
            .and_then(|v| v["findings"].as_array())
            .map_or(0, Vec::len);
        ensure!(
            (selected_warnings == 0 || accepts_warnings)
                && optimum.constraint_warnings == selected_warnings,
            "persisted resolution candidate warnings differ from canonical optimum"
        );
        ensure!(
            optimum.parameters == resolution.selected
                && optimum.isolation_findings == selected_isolation
                && optimum
                    .objective_ranks
                    .as_ref()
                    .is_some_and(|ranks| ranks.len() == resolution.objectives.len()),
            "persisted resolution selected assignment differs from canonical optimum"
        );
        for (obj_name, expected_ranks) in [
            (
                "RT_PREFERRED_PORT",
                resolution
                    .port_preference_assessments
                    .iter()
                    .map(|a| a.rank)
                    .collect::<Vec<_>>(),
            ),
            (
                "RT_PREFERRED_RACK_U",
                resolution
                    .placement_preference_assessments
                    .iter()
                    .map(|a| a.rank)
                    .collect::<Vec<_>>(),
            ),
            (
                "RT_PREFERRED_ROUTE",
                resolution
                    .route_preference_assessments
                    .iter()
                    .map(|a| a.rank)
                    .collect::<Vec<_>>(),
            ),
        ] {
            if !expected_ranks.is_empty() {
                if let Some(axis) = resolution.objectives.iter().position(|o| o == obj_name) {
                    if decision["candidates"][best]["objective_ranks"][axis]
                        .get("tile_runs")
                        .is_some()
                    {
                        // Folded tile_runs are verified against the DAG weights in `verify_rack_search`.
                        continue;
                    }
                    ensure!(
                        saved.objective_axis_equal(best, axis, &expected_ranks),
                        "persisted resolution objective_ranks for {obj_name} differs from recorded preference assessments"
                    );
                }
            }
        }
        verify_non_selected_candidates(resolution, accepts_isolation, accepts_warnings)?;
    }
    Ok(())
}

/// Resolve an authored HDL pin selector (`p`, `p[idx]`, or percent-escaped name) against
/// `wire_binding` + `wire_shape` for `(owner, cell)`, returning `(canonical_pin, net)` where
/// `canonical_pin` matches `physical_port.pin` and `net` is the resolved wire index.
fn resolve_pin_binding(
    db: &Connection,
    owner: &str,
    cell: &str,
    pin: &str,
) -> Result<Option<(String, i64)>> {
    let (escaped_base, idx) = match pin.strip_suffix(']').and_then(|s| s.rsplit_once('[')) {
        Some((b, rest)) => (
            b,
            Some(rest.parse::<i64>().context("malformed indexed pin")?),
        ),
        None => (pin, None),
    };
    let raw_base = fabric_verilog::identity::unescape(escaped_base)
        .unwrap_or_else(|_| escaped_base.to_owned());
    resolve_raw_pin_binding(db, owner, cell, &raw_base, idx)
}

fn resolve_raw_pin_binding(
    db: &Connection,
    owner: &str,
    cell: &str,
    raw_base: &str,
    idx: Option<i64>,
) -> Result<Option<(String, i64)>> {
    let row: Option<(i64, i64, i64, i64, i64)> = db
        .query_row(
            "select wb.shape, wb.first, wb.step, wb.net, coalesce(sum(ws.width), 0)
             from wire_binding wb
             left join wire_shape ws on ws.shape = wb.shape
             where wb.owner=?1 and wb.cell=?2 and wb.pin=?3
             group by wb.shape, wb.first, wb.step, wb.net",
            params![owner, cell, raw_base],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((shape, first, step, base, width)) = row else {
        return Ok(None);
    };
    let pos = if width == 1 {
        match idx {
            None => 0,
            Some(i) if i == first => 0,
            _ => return Ok(None),
        }
    } else {
        match (step, idx) {
            (s, Some(i)) if s != 0 && (i - first) % s == 0 => {
                let pos = (i - first) / s;
                if pos < 0 || pos >= width {
                    return Ok(None);
                }
                pos
            }
            _ => return Ok(None),
        }
    };
    let delta: Option<i64> = db
        .query_row(
            "select delta + (?2 - position) from wire_shape
             where shape=?1 and position <= ?2 and ?2 < position + width",
            params![shape, pos],
            |r| r.get(0),
        )
        .optional()?;
    let Some(delta) = delta else {
        return Ok(None);
    };
    let canonical_pin = if step == 0 {
        raw_base.to_owned()
    } else {
        format!("{raw_base}[{}]", first + step * pos)
    };
    Ok(Some((canonical_pin, base + delta)))
}

fn resolve_hierarchy_port_binding(
    db: &Connection,
    owner: &str,
    base_address: &str,
    net: i64,
) -> Result<Option<(String, Option<String>)>> {
    fn walk(
        db: &Connection,
        owner: &str,
        base_address: &str,
        net: i64,
        depth: usize,
        visited: &mut BTreeSet<(String, i64)>,
    ) -> Result<Vec<(String, Option<String>)>> {
        if depth >= 256 || !visited.insert((owner.to_owned(), net)) {
            return Ok(Vec::new());
        }
        let mut stmt = db.prepare_cached(
            "select wb.cell, c.child, d.kind, wb.pin, wb.shape, wb.first, wb.step, wb.net
             from wire_binding wb
             join cell c on c.owner = wb.owner and c.name = wb.cell
             join definition d on d.id = c.child
             where wb.owner = ?1 and wb.cell <> '' and d.kind <> 'connection'
               and wb.least <= ?2 and ?2 < wb.past",
        )?;
        let mut rows = stmt.query(params![owner, net])?;
        let mut candidates = Vec::new();
        while let Some(r) = rows.next()? {
            candidates.push((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
            ));
        }
        let mut hits = Vec::new();
        let mut s_stmt =
            db.prepare_cached("select position, delta, width from wire_shape where shape = ?1")?;
        for (cell, child_def, child_kind, cpin, shape, first, step, base) in candidates {
            let next_addr = if base_address.is_empty() {
                cell.clone()
            } else {
                format!("{base_address}/{cell}")
            };
            let mut s_rows = s_stmt.query([shape])?;
            while let Some(sr) = s_rows.next()? {
                let pos0: i64 = sr.get(0)?;
                let delta: i64 = sr.get(1)?;
                let width: i64 = sr.get(2)?;
                let offset = net - (base + delta);
                if !(0..width).contains(&offset) {
                    continue;
                }
                let pos = pos0 + offset;
                let pin_name = if step == 0 {
                    cpin.clone()
                } else {
                    format!("{cpin}[{}]", first + step * pos)
                };
                if child_kind == "hierarchy" {
                    let child_idx = (step != 0).then_some(first + step * pos);
                    if let Some((_, child_net)) =
                        resolve_raw_pin_binding(db, &child_def, "", &cpin, child_idx)?
                    {
                        hits.extend(walk(
                            db,
                            &child_def,
                            &next_addr,
                            child_net,
                            depth + 1,
                            visited,
                        )?);
                    }
                } else {
                    let terminal: Option<String> = db
                        .query_row(
                            "select terminal from physical_port where owner=?1 and pin=?2",
                            params![child_def, pin_name],
                            |tr| tr.get(0),
                        )
                        .optional()?;
                    if terminal.is_some() {
                        hits.push((next_addr.clone(), terminal));
                    }
                }
            }
        }
        visited.remove(&(owner.to_owned(), net));
        Ok(hits)
    }
    let mut visited = BTreeSet::new();
    let mut hits = walk(db, owner, base_address, net, 0, &mut visited)?;
    if hits.len() == 1 {
        Ok(hits.pop())
    } else {
        Ok(None)
    }
}

/// The publisher also reads its installed wiring while it is still computing the decision.
fn load_installed_facts(
    db: &Connection,
    needs_graph: impl FnOnce(&StoredModel) -> bool,
) -> Result<(
    StoredModel,
    Option<crate::build::scoped::evaluation_capture::Capture>,
)> {
    let model = read_normalized(db)?;
    verify_proof_declarations(db, &model)?;
    let mut stored = StoredModel::new(model)?;
    stored.from_physical_snapshot = true;
    visit(
        db,
        "select path,sha256,kind from source_artifact order by path",
        |r| {
            stored.sources.push(SourceArtifact {
                path: r.get(0)?,
                sha256: r.get(1)?,
                kind: r.get(2)?,
            });
            Ok(())
        },
    )?;
    visit(db, "select result from validation order by position", |r| {
        stored
            .checks
            .push(serde_json::from_str(r.get_ref(0)?.as_str()?)?);
        Ok(())
    })?;
    visit(db, "select name,result from assessment", |r| {
        stored
            .producer
            .insert(r.get(0)?, serde_json::from_str(r.get_ref(1)?.as_str()?)?);
        Ok(())
    })?;
    let (profile, frontend, version, constraints): (String, String, String, String) = db
        .query_row(
            "select profile,frontend,version,constraints_profile from compiler",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
    stored.tool_version = version;
    stored.producer.insert(
        ELABORATION_FACT.into(),
        serde_json::json!({
            "profile":profile, "tool_version":frontend, "constraints_profile":constraints,
        }),
    );
    stored.bindings = read_bindings(db)?;
    crate::build::paths::hold_cable_map_bindings(&stored)?;
    if needs_graph(&stored) {
        stored.graph = crate::term_graph::derive::derive(&stored)?;
    }
    use crate::build::scoped::fixed_port_aliases::{self, Ranges};
    let declarations = crate::build::scoped::evaluation_capture::Capture::read(&stored)?;
    let mut ranges = match declarations.as_ref() {
        Some(capture) => indexed_port_ranges(db, &stored.model, capture)?,
        None => BTreeMap::new(),
    };
    visit(
        db,
        "select term,name,result from definition_assessment",
        |r| {
            let term: u32 = r.get(0)?;
            let name = r.get_ref(1)?.as_str()?;
            let mut value: Value = serde_json::from_str(r.get_ref(2)?.as_str()?)?;
            if name == "service_bindings" {
                let _: crate::verilog_services::ServiceBindings =
                    serde_json::from_value(value.clone())?;
            }
            if name == fixed_port_aliases::FACT {
                if let Some(primary) = ranges.remove(&TermKey(term)) {
                    let mut merged: Ranges = serde_json::from_value(value)?;
                    for (name, declaration) in primary {
                        if let Some(saved) = merged.insert(name, declaration) {
                            ensure!(
                                saved == declaration,
                                "saved pin range differs from its physical declaration"
                            );
                        }
                    }
                    value = serde_json::to_value(merged)?;
                }
            }
            stored
                .graph
                .set_term_fact(i64::from(term), name, json_text(&value)?);
            Ok(())
        },
    )?;
    for (term, ranges) in ranges {
        stored.graph.set_term_fact(
            i64::from(term.0),
            fixed_port_aliases::FACT,
            json_text(&serde_json::to_value(ranges)?)?,
        );
    }
    if let Some(capture) = &declarations {
        verify_installation_clauses(db, &stored, capture)?;
    }
    Ok((stored, declarations))
}

/// Replay placement choices from the same installed geometry used by the solver.
pub(super) fn verify_rack_search(
    stored: &StoredModel,
    capture: &crate::build::scoped::evaluation_capture::Capture,
) -> Result<()> {
    use crate::verilog_placement_choice::{self as placement, SavedRackConstraints};
    use fabric_verilog::constraints::ConstraintProperty as P;

    let root = capture.root_constraints();
    let has_search = root
        .obligations
        .iter()
        .map(|o| o.property)
        .chain(
            capture
                .block_scopes()
                .flat_map(|(_, _, _, rows)| rows.iter().map(|r| r.obligation.property)),
        )
        .any(|p| matches!(p, P::AllowedRackU | P::PreferredRackU));
    if !has_search {
        return Ok(());
    }
    let model = &stored.model;
    let decision = stored
        .producer
        .get("resolution")
        .context("rack search lacks its resolution")?;
    let resolution = resolution_ranks::read(&serde_json::to_string(decision)?)?;
    let rack = if capture.has_scoped_rack_units() {
        let mut saved = placement::saved_rack_search(capture, model)?;
        if let SavedRackConstraints::Folded { constraints, .. } = &mut saved {
            constraints.source_documents = capture.source_documents().clone();
        }
        saved
    } else {
        let mut named = root.clone();
        named
            .obligations
            .retain(|o| placement::rack_unit_input(o.property));
        SavedRackConstraints::Flat(named)
    };
    let folded = matches!(rack, SavedRackConstraints::Folded { .. });
    placement::validate_saved_starts(
        resolution.evidence(),
        rack.constraints(),
        resolution.canonical_optimum(),
        |target| rack_start_at(model, target),
    )?;
    let mut constraints = rack.constraints().clone();
    if folded {
        constraints
            .obligations
            .extend(placement::folded_fixed_rack_clauses(
                capture,
                model,
                rack.constraints(),
            )?);
    }
    let geometry = ranked_fixed_routes::installation::rack_geometry(
        &stored.sources,
        &constraints,
        model,
        &stored.bindings,
        None,
    )?;
    let stock = rack_stock_constraints(stored, capture)?;
    let slots = stock
        .as_ref()
        .map(crate::verilog_link_requests::cell_stock_slots)
        .transpose()?
        .flatten()
        .unwrap_or_default();
    let replay = ranked_fixed_routes::RackReachReplay::from_model(
        capture,
        &constraints,
        &resolution.evidence().selected_ports,
        (model, &stored.bindings),
        &slots,
        folded,
        |name| {
            stored
                .producer
                .get(name)
                .map(serde_json::to_string)
                .transpose()
                .map_err(Into::into)
        },
    )?;
    let mut proofs = RejectionProofs::default();
    if let Some(value) = stored.producer.get(crate::build::port_pools::FACT) {
        let wiring = serde_json::from_value(value.clone())?;
        let constraints = capture
            .port_constraints(
                || Ok(model.clone()),
                Some(&wiring),
                crate::build::port_pools::port_mode_objectives(&resolution.evidence().objectives),
                true,
            )?
            .context("ranked port search lacks its authored declarations")?;
        let mut resolver = ModelResolver::new(model);
        ranked_ports::verify_wiring(
            stored,
            wiring,
            &resolution,
            &constraints,
            None,
            &mut proofs,
            |cables| {
                if constraints.obligations.iter().any(|o| {
                    o.kind == fabric_verilog::constraints::ObjectKind::Net
                        && crate::build::passive_requirements::hard_requirement(o.property)
                }) {
                    ranked_ports::mode_targets(
                        &constraints,
                        |target| resolver.resolve(target),
                        |term| {
                            Ok(stored
                                .graph
                                .term_fact(
                                    i64::from(term.0),
                                    crate::build::scoped::net_bindings::FACT,
                                )
                                .map(str::to_owned))
                        },
                        cables,
                    )
                    .map(Some)
                } else {
                    Ok(None)
                }
            },
            |choices| cable_choices::check_selected_modes(stored, choices),
        )?;
    }
    stock_choices::verify_stock_rejections(stored, capture, &resolution, &slots, &mut proofs)?;
    hold_rack_candidates(
        &rack,
        &resolution,
        geometry.as_ref(),
        replay,
        &slots,
        &mut proofs,
    )?;
    proofs.verify_verdicts(resolution.evidence(), false)
}

fn rack_start_at(model: &Model, target: &str) -> Result<Option<u64>> {
    let mut resolver = ModelResolver::new(model);
    resolver.resolve_instance(target)?;
    for (prefix, rel) in target
        .rmatch_indices('/')
        .map(|(cut, _)| (&target[..cut], &target[cut + 1..]))
        .chain(std::iter::once(("", target)))
    {
        let owner = resolver.resolve(prefix)?;
        if !owner.rest.is_empty() {
            continue;
        }
        let key = RowKey {
            term: owner.term,
            table: Table::DeviceRackPlacements,
            key: format!("{}/{rel}", fabric_model::normalized::REL),
        };
        if let Some(base) = model.rows.get(&key) {
            let start = model
                .context_overrides
                .iter()
                .find(|c| {
                    c.term == key.term
                        && c.context == owner.context
                        && c.table == Table::DeviceRackPlacements
                        && c.key == key.key
                        && c.pointer == "/start_u"
                })
                .and_then(|c| c.value.as_u64())
                .or_else(|| base["start_u"].as_u64());
            return Ok(start);
        }
    }
    Ok(None)
}

/// Stock choices on an installed cable constrain that cable. Only authored link
/// requests introduce a stock dimension into the rack search.
fn rack_stock_constraints(
    stored: &StoredModel,
    capture: &crate::build::scoped::evaluation_capture::Capture,
) -> Result<Option<fabric_verilog::constraints::ConstraintSet>> {
    use crate::verilog_link_requests as requests;
    let root = capture.root_constraints();
    let scoped = capture.has_scoped_cell_stock_clauses();
    if !scoped
        && !root.obligations.iter().any(|o| {
            o.kind == fabric_verilog::constraints::ObjectKind::Cell
                && requests::stock_property(o.property)
        })
    {
        return Ok(None);
    }
    let model = &stored.model;
    let mut installed = BTreeSet::new();
    let mut count = 0u128;
    for &owner in model.terms.keys() {
        let copies = model.placement_counts[&owner];
        if copies == 0 {
            continue;
        }
        let decoded = stored
            .graph
            .term_fact(i64::from(owner.0), LINK_REQUESTS_FACT)
            .map(requests::decode_term_fact)
            .transpose()?;
        let mut declared: BTreeMap<_, _> = decoded
            .iter()
            .flat_map(|fact| &fact.realizations)
            .map(|r| (r.request.as_str(), r.stock.as_str()))
            .collect();
        for (index, cell) in model.cells_of(owner).iter().enumerate() {
            let child = &model.terms[&model.terms[&cell.child].variant_of.unwrap_or(cell.child)];
            if let Some(stock) = declared.remove(cell.name.as_str()) {
                ensure!(
                    cell.specification.as_deref() == Some(stock),
                    "installed stock differs at {}",
                    cell.name
                );
            } else if child.label == cell.original_module || !child.label.contains("@#cable_stock=")
            {
                continue;
            }
            installed.insert((owner, LocalCell(u32::try_from(index)?)));
            count = count
                .checked_add(copies)
                .context("stock request count overflow")?;
        }
        ensure!(declared.is_empty(), "stock realization has no placing cell");
    }
    let mut resolver = ModelResolver::new(model);
    let mut is_request = |target: &str| {
        Ok(resolver
            .resolve_instance(target)
            .ok()
            .and_then(|at| at.chain.last().copied())
            .is_some_and(|at| installed.contains(&at)))
    };
    let placed = capture.placed_stock_constraints(model, count, &mut is_request)?;
    let Some(clauses) = placed
        .as_ref()
        .or_else(|| (!capture.has_scoped_stock_clauses()).then_some(root))
    else {
        return Ok(None);
    };
    link_request_constraints(clauses, is_request).map(Some)
}

/// Resolve a pin through the same declared bit order used by physical wiring.
fn indexed_port_ranges(
    db: &Connection,
    model: &Model,
    capture: &crate::build::scoped::evaluation_capture::Capture,
) -> Result<BTreeMap<TermKey, crate::build::scoped::fixed_port_aliases::Ranges>> {
    use crate::build::scoped::fixed_port_aliases::{indexed_ports, Range, Ranges};
    let mut ranges = BTreeMap::<TermKey, Ranges>::new();
    for (term, pin) in indexed_ports(model, capture)? {
        let definition = &model.terms[&term];
        let owner = &model.terms[&definition.variant_of.unwrap_or(term)].label;
        let (first, step, width): (i64, i64, i64) = db
            .prepare_cached(
                "select b.first,b.step,(select sum(width) from wire_shape where shape=b.shape)
             from wire_binding b where b.owner=? and b.cell='' and b.pin=?",
            )?
            .query_row(params![owner, pin], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        ensure!(
            width > 0 && ((step == 0 && width == 1) || step == 1 || step == -1),
            "invalid HDL declaration range on {owner}:{pin}"
        );
        let offset = if step == -1 {
            first
                .checked_sub(width - 1)
                .context("HDL declaration offset overflow")?
        } else {
            first
        };
        ranges.entry(term).or_default().insert(
            pin,
            Range {
                offset,
                width: usize::try_from(width)?,
                ascending: step == -1,
            },
        );
    }
    Ok(ranges)
}

/// Compare the addressable clause rows with the declarations used by the resolver.
fn verify_installation_clauses(
    db: &Connection,
    stored: &StoredModel,
    capture: &crate::build::scoped::evaluation_capture::Capture,
) -> Result<()> {
    use crate::build::scoped::evaluation_capture::Capture;
    use crate::build::term_build::authored_clause;
    let top: String = db.query_row("select top from snapshot", [], |r| r.get(0))?;
    let mut actuals = Vec::new();
    visit(
        db,
        "select owner,target,rule,value,location,sets from authored_clause order by rowid",
        |row| {
            let value: Value = serde_json::from_str(row.get_ref(3)?.as_str()?)?;
            let sets: Value = serde_json::from_str(row.get_ref(5)?.as_str()?)?;
            actuals.push(serde_json::json!({
                "owner": row.get_ref(0)?.as_str()?,
                "target": row.get_ref(1)?.as_str()?,
                "rule": row.get_ref(2)?.as_str()?,
                "value": value,
                "location": row.get_ref(4)?.as_str()?,
                "sets": sets,
            }));
            Ok(())
        },
    )?;
    let mut actual_iter = actuals.into_iter();
    for item in &capture.root_constraints().obligations {
        let expected = authored_clause(
            &top,
            &item.target,
            item.property,
            &item.value,
            &item.origins,
            &[],
        )?;
        let Some(actual) = actual_iter.next() else {
            bail!("authored clauses omit an installation requirement");
        };
        ensure!(
            expected == actual,
            "authored clause differs from installation evidence at {}",
            actual["location"]
        );
    }
    let mut scoped: Vec<_> = capture
        .block_scopes()
        .flat_map(|(id, owner, _, clauses)| clauses.iter().map(move |clause| (id, owner, clause)))
        .collect();
    scoped.sort_by_key(|(_, _, clause)| clause.ordinal);
    let mut scoped_iter = scoped.into_iter().peekable();
    let mut derived_owners: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let model = &stored.model;
    for actual in actual_iter {
        let authored_owner = actual["owner"]
            .as_str()
            .context("authored clause owner must be text")?;
        let Some(&(_, next_owner, _)) = scoped_iter.peek() else {
            bail!(
                "authored clause differs from installation evidence at {}",
                actual["location"]
            );
        };
        if next_owner == authored_owner {
            let (_, _, clause) = scoped_iter.next().expect("peeked scoped clause");
            let item = &clause.obligation;
            let expected = authored_clause(
                authored_owner,
                &item.target,
                item.property,
                &item.value,
                &item.origins,
                &clause.value_sets,
            )?;
            ensure!(
                expected == actual,
                "authored clause differs from installation evidence at {}",
                actual["location"]
            );
        } else if Capture::is_placed_author(next_owner, authored_owner) {
            let scope_ids = match derived_owners.entry(authored_owner.to_owned()) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let expected_bases: BTreeSet<TermKey> = model
                        .terms
                        .iter()
                        .filter(|(_, t)| {
                            t.variant_of.is_none()
                                && Capture::is_placed_author(&t.label, authored_owner)
                        })
                        .filter_map(|(&base, _)| {
                            let count: u128 = model
                                .terms
                                .iter()
                                .filter(|(&k, vt)| k == base || vt.variant_of == Some(base))
                                .filter_map(|(k, _)| model.placement_counts.get(k))
                                .copied()
                                .sum();
                            (count > 0).then_some(base)
                        })
                        .collect();
                    ensure!(
                        !expected_bases.is_empty(),
                        "authored clause differs from installation evidence at {}",
                        actual["location"]
                    );
                    let mut ids = BTreeSet::new();
                    let mut covered_bases = BTreeSet::new();
                    for (scope_id, scope_def, scope_placements, _) in capture.block_scopes() {
                        if scope_def == authored_owner
                            || !Capture::is_placed_author(scope_def, authored_owner)
                        {
                            continue;
                        }
                        let authors = Capture::effective_authors(
                            model,
                            TermKey(scope_id),
                            scope_def,
                            scope_placements,
                        )
                        .with_context(|| {
                            format!(
                                "authored clause differs from installation evidence at {}",
                                actual["location"]
                            )
                        })?;
                        ensure!(
                            !authors.is_empty(),
                            "authored clause differs from installation evidence at {}",
                            actual["location"]
                        );
                        for author in authors {
                            ensure!(
                                covered_bases.insert(author),
                                "authored clause differs from installation evidence at {}",
                                actual["location"]
                            );
                        }
                        ids.insert(scope_id);
                    }
                    ensure!(
                        !ids.is_empty() && covered_bases == expected_bases,
                        "authored clause differs from installation evidence at {}",
                        actual["location"]
                    );
                    entry.insert(ids)
                }
            };
            let mut seen_ids = BTreeSet::new();
            for _ in 0..scope_ids.len() {
                let Some((scope_id, _, clause)) = scoped_iter.next() else {
                    bail!(
                        "authored clause differs from installation evidence at {}",
                        actual["location"]
                    );
                };
                ensure!(
                    scope_ids.contains(&scope_id) && seen_ids.insert(scope_id),
                    "authored clause differs from installation evidence at {}",
                    actual["location"]
                );
                let item = &clause.obligation;
                let expected = authored_clause(
                    authored_owner,
                    &item.target,
                    item.property,
                    &item.value,
                    &item.origins,
                    &clause.value_sets,
                )?;
                ensure!(
                    expected == actual,
                    "authored clause differs from installation evidence at {}",
                    actual["location"]
                );
            }
        } else {
            bail!(
                "authored clause differs from installation evidence at {}",
                actual["location"]
            );
        }
    }
    ensure!(
        scoped_iter.next().is_none(),
        "authored clauses omit an installation requirement"
    );
    crate::build::scoped::net_bindings::verify_selectors(stored, capture)
}

fn read_bindings(db: &Connection) -> Result<TermBindings> {
    let mut bindings = TermBindings::default();
    if db.query_row("select exists(select 1 from sqlite_schema where type='table' and name='component_binding')", [], |row| row.get::<_, bool>(0))? {
        visit(db, "select id,value from component_specification", |r| {
            bindings.specifications.insert(r.get(0)?, serde_json::from_str(r.get_ref(1)?.as_str()?)?);
            Ok(())
        })?;
        visit(db, "select id,value from component_binding", |r| {
            let id: String = r.get(0)?;
            let binding: Value = serde_json::from_str(r.get_ref(1)?.as_str()?)?;
            crate::verilog_persistence::verify_complete_binding(&id, &binding, &bindings.specifications)?;
            bindings.bindings.insert(id, binding);
            Ok(())
        })?;
        visit(db, "select term,binding from installed_component", |r| {
            let id: String = r.get(1)?;
            ensure!(bindings.bindings.contains_key(&id), "installed component has unknown binding {id}");
            bindings.terms.insert(TermKey(r.get(0)?), id);
            Ok(())
        })?;
        return Ok(bindings);
    }
    // Earlier physical archives stored the complete bound specification at each definition.
    let mut bound = Vec::new();
    visit(
        db,
        "select t.id,c.owner,c.bound from component c join physical_term t
            on t.definition=c.owner and t.base is null order by t.id",
        |r| {
            bound.push((
                TermKey(r.get(0)?),
                r.get::<_, String>(1)?,
                serde_json::from_str(r.get_ref(2)?.as_str()?)?,
            ));
            Ok(())
        },
    )?;
    let mut tables = crate::verilog_persistence::ComponentTables::default();
    for (term, owner, spec) in &bound {
        bindings.terms.insert(*term, tables.add(owner, spec)?);
    }
    let (specs, records) = tables.into_values()?;
    bindings.specifications = serde_json::from_value(specs)?;
    bindings.bindings = serde_json::from_value(records)?;
    Ok(bindings)
}
