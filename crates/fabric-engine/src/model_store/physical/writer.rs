//! Publish the compiler's checked installation in one SQLite transaction in a private file.
use super::compiler::{CheckedDesign, InstallationEvidence, SourceReport};
use anyhow::{ensure, Context, Result};

use fabric_verilog::project::Project;
use rusqlite::{params, Connection};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

mod structure;

pub struct Publisher<'a> {
    db: Connection,
    output: PathBuf,
    project: &'a Project,
    saved_sources: Option<(&'a [crate::model_store::SourceArtifact], &'a [String])>,
    incomplete: Option<(u128, String)>,
}

impl<'a> Publisher<'a> {
    /// The caller owns a private archive directory and publishes the whole directory
    /// after all checks, SQLite writes and certificates have succeeded.
    pub fn new(output: &Path, project: &'a Project) -> Result<Self> {
        let mut file = std::fs::OpenOptions::new();
        file.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut file, 0o600);
        file.open(output)
            .with_context(|| format!("create private model {}", output.display()))?;
        let db = Connection::open(output)?;
        db.execute_batch("BEGIN")?;
        db.execute_batch(include_str!("writer/schema.sql"))?;
        Ok(Self {
            db,
            output: output.to_owned(),
            project,
            saved_sources: None,
            incomplete: None,
        })
    }

    pub(crate) fn set_saved_sources(
        &mut self,
        saved_sources: Option<(&'a [crate::model_store::SourceArtifact], &'a [String])>,
    ) {
        self.saved_sources = saved_sources;
    }

    pub fn write(&mut self, compiled: CheckedDesign<'_, '_>) -> Result<SourceReport> {
        let CheckedDesign {
            cx,
            physical,
            clauses,
            pools,
            evidence: installation,
            checks,
            engineering,
            assessments,
            mut scoped_assessments,
            choices,
            incomplete,
        } = compiled;
        let db = &self.db;
        let design = cx.design();
        self.incomplete = incomplete;
        let evidence = &design.evidence;
        db.execute(
            "insert into compiler values(?,?,?,?)",
            params![
                evidence.profile,
                evidence.tool_version,
                env!("CARGO_PKG_VERSION"),
                fabric_verilog::tcl_tool::TCL_PROFILE
            ],
        )?;
        let relative = crate::build::term_build::relative_evidence(&self.project.root, evidence)?;
        let sources = crate::build::term_build::sources(self.project, evidence, &relative);
        super::write_sources(db, &sources, self.saved_sources)?;
        let mut documents = HashMap::new();
        for (source, input) in sources.iter().zip(&evidence.inputs) {
            documents.insert(input.path.as_path(), source.path.as_str());
            documents.insert(Path::new(&source.path), source.path.as_str());
        }
        let direct;
        let bindings = match installation {
            InstallationEvidence::Ranked {
                bindings,
                assessments,
                term_facts,
            } => {
                super::write_choice_evidence(db, assessments, term_facts)?;
                bindings
            }
            InstallationEvidence::Direct(authored, constraints) => {
                super::write_declarations(
                    db,
                    cx,
                    authored,
                    constraints,
                    physical,
                    engineering.retained_constraints(true),
                    &sources,
                    &mut scoped_assessments,
                )?;
                direct = crate::build::term_build::term_bindings(cx)?;
                &direct
            }
        };
        super::write_bindings(db, bindings)?;
        structure::write(db, cx, physical, pools, &documents)?;
        for (i, row) in checks.report.checks().iter().enumerate() {
            db.prepare_cached("insert into validation values(?,?)")?
                .execute(params![i64::try_from(i)?, serde_json::to_string(row)?])?;
        }
        super::write_normalized(db, physical)?;
        for clause in clauses {
            db.prepare_cached("insert into authored_clause values(?,?,?,?,?,?)")?
                .execute(params![
                    clause["owner"].as_str(),
                    clause["target"].as_str(),
                    clause["rule"].as_str(),
                    clause["value"].to_string(),
                    clause
                        .get("sets")
                        .map_or_else(|| "[]".to_string(), Value::to_string),
                    clause["location"].as_str()
                ])?;
        }
        for (name, row) in assessments {
            db.prepare_cached("insert into assessment values(?,?)")?
                .execute(params![name, row.to_string()])?;
        }
        use crate::term_graph::Val;
        for row in scoped_assessments.rows("term_fact") {
            let [Val::Int(term), Val::Text(name), Val::Text(value)] = row.as_slice() else {
                anyhow::bail!("invalid scoped assessment row");
            };
            db.prepare_cached("insert into definition_assessment values(?,?,?)")?
                .execute(params![term, name, value])?;
        }
        for (ordinal, choice) in choices.into_iter().enumerate() {
            db.prepare_cached("insert into device_choice values(?,?,?,?)")?
                .execute(params![
                    choice.assessment.specification,
                    serde_json::to_string(&choice.placement)?,
                    i64::try_from(ordinal)?,
                    serde_json::to_string(&choice.assessment)?
                ])?;
        }
        super::write_cable_choices(db, cx, engineering, &self.project.manifest.objectives)?;
        Ok(checks)
    }

    pub fn finish(
        self,
        decision: &Value,
        project_inventory: Option<&dyn Fn(&Path, &Path) -> Result<Vec<u8>>>,
    ) -> Result<()> {
        self.db.execute(
            "insert into assessment values('resolution',?)",
            [decision.to_string()],
        )?;
        self.db.execute_batch(include_str!("writer/indexes.sql"))?;
        self.db.execute_batch("COMMIT")?;
        if self.project.root.join("import-record.json").is_file() {
            // Resolve reviewed observations with the same saved-model reader used by callers.
            let project = project_inventory
                .context("reviewed inventory projection requires an inventory reader")?;
            let result = project(&self.output, &self.project.root)?;
            #[derive(serde::Deserialize)]
            struct Inventory {
                observations: Vec<[String; 5]>,
                open: Vec<String>,
            }
            let inventory: Inventory = serde_json::from_slice(&result)?;
            self.db.execute_batch("BEGIN")?;
            for fields in inventory.observations {
                self.db
                    .prepare_cached("insert into observation values(?,?,?,?,?)")?
                    .execute(fields)?;
            }
            if let Some((count, diag)) = self.incomplete {
                ensure!(
                    inventory.open.len() as u128 == count,
                    "[E2:NicCoverage] {diag}"
                );
                self.db.execute(
                    "insert into incomplete values('E2:NicCoverage',?)",
                    [serde_json::to_string(&inventory.open)?],
                )?;
            }
            self.db.execute_batch("COMMIT")?;
        } else if let Some((_, diag)) = self.incomplete {
            anyhow::bail!("[E2:NicCoverage] {diag}");
        }
        self.db.close().map_err(|(_, e)| e)?;
        Ok(())
    }
}
