//! Export complete records from the sealed term reader. The result is already a
//! full listing of the selected kinds. Use a private disk spool to retain the
//! flat contract's canonical order without building a resident relation index.

use crate::{
    contract_semantics::{canonical, identity},
    generated::RtEntityRef,
    identity_order::{compare_identities, compare_relations},
    service::Cancellation,
    term_session::{TermSession, TermSessionError, DOMAIN, SERVED},
};
use rusqlite::params;
use serde_json::Value;
use std::{cmp::Ordering, path::Path};

impl TermSession {
    pub(crate) fn visit_export_records(
        &self,
        kinds: &[&str],
        scratch: &Path,
        cancel: &Cancellation,
        mut write: impl FnMut(Value) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        if kinds.iter().any(|kind| *kind != "relation") {
            ordered_records(
                scratch,
                cancel,
                compare_identities,
                |record| self.visit_export_entities(kinds, cancel, record),
                &mut write,
            )?;
        }
        if kinds.contains(&"relation") {
            ordered_records(
                scratch,
                cancel,
                compare_relations,
                |record| self.visit_export_relations(cancel, record),
                write,
            )?;
        }
        Ok(())
    }

    fn visit_export_entities(
        &self,
        kinds: &[&str],
        cancel: &Cancellation,
        mut consume: impl FnMut(String, Value) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        use crate::term_machine::EntityKind;

        let mut emit = |entity: Value| -> anyhow::Result<()> {
            anyhow::ensure!(!cancel.is_cancelled(), TermSessionError::Cancelled);
            let key = canonical(&identity(&entity));
            let entity: RtEntityRef = serde_json::from_value(entity)?;
            let detail = crate::term_inspect::detail(self, &entity, cancel)?;
            consume(key, serde_json::to_value(detail)?)
        };

        for (name, kind) in SERVED {
            if !kinds.contains(&name) {
                continue;
            }
            if kind == EntityKind::ServiceResource {
                for resource in self.machine.fabric_resource_entities() {
                    emit(self.identity(resource)?.0)?;
                }
            }
            let mut after = None;
            loop {
                anyhow::ensure!(!cancel.is_cancelled(), TermSessionError::Cancelled);
                let page = if kind == EntityKind::ServiceResource {
                    self.machine
                        .page_internal_resources(None, after.as_ref(), 128)?
                } else {
                    self.machine.page(&[kind], after.as_ref(), 128)?
                };
                for entity in page.items {
                    emit(self.identity(&entity)?.0)?;
                }
                after = page.next;
                if after.is_none() {
                    break;
                }
            }
        }
        if kinds.contains(&DOMAIN) {
            let mut after = None;
            loop {
                anyhow::ensure!(!cancel.is_cancelled(), TermSessionError::Cancelled);
                let domains = self.domain_entities(after, 128)?;
                if domains.is_empty() {
                    break;
                }
                for (position, mut summary) in domains {
                    emit(summary["entity"].take())?;
                    after = Some(position);
                }
            }
        }
        Ok(())
    }
}

fn ordered_records(
    scratch: &Path,
    cancel: &Cancellation,
    compare: fn(&str, &str) -> Ordering,
    collect: impl FnOnce(&mut dyn FnMut(String, Value) -> anyhow::Result<()>) -> anyhow::Result<()>,
    mut write: impl FnMut(Value) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let temp = tempfile::tempdir_in(scratch)?;
    let mut database = rusqlite::Connection::open(temp.path().join("records.sqlite"))?;
    database.create_collation("contract_order", compare)?;
    database.execute_batch(
        "PRAGMA journal_mode = OFF;
         PRAGMA cache_size = -8192;
         CREATE TABLE records (
             key TEXT COLLATE contract_order PRIMARY KEY,
             record BLOB NOT NULL
         ) WITHOUT ROWID;",
    )?;
    let transaction = database.transaction()?;
    {
        let mut insert =
            transaction.prepare("INSERT INTO records (key, record) VALUES (?1, ?2)")?;
        collect(&mut |key, record| {
            let bytes = serde_json::to_vec(&record)?;
            insert.execute(params![key, bytes])?;
            Ok(())
        })?;
    }
    transaction.commit()?;
    let mut sorted = database.prepare("SELECT record FROM records ORDER BY key")?;
    let mut rows = sorted.query([])?;
    while let Some(row) = rows.next()? {
        anyhow::ensure!(!cancel.is_cancelled(), TermSessionError::Cancelled);
        let raw: Vec<u8> = row.get(0)?;
        write(serde_json::from_slice(&raw)?)?;
    }
    Ok(())
}
