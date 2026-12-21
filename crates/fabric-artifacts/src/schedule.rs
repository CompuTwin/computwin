//! The cable schedule written from rows that are never all held (RT-ARCH-1030).
//!
//! A row carries what the term model states of one cable; the labels come from codes that are
//! global to the design (a prefix that collides is extended), so they are resolved from a stream
//! of the cable identities first ([`CableLabelCodes`]) and each row is written as it is made.
use anyhow::Result;
use std::io::Write;
use std::path::Path;

use crate::labels::{self, LabelSubject, StreamedLabelCodes, MIN_CODE_CHARS};

/// How much of the identities of the cables one sort run holds.
const SORT_RUN_BYTES: usize = 64 << 20;

/// The label codes of the cables of a design, from a stream of their identities.
pub struct CableLabelCodes(StreamedLabelCodes);

impl CableLabelCodes {
    /// The codes of `cable_ids`, each listed once. The spill files of the sort live in a
    /// directory made inside `spill_parent` and removed before this returns.
    pub fn build(
        cable_ids: impl IntoIterator<Item = Result<String>>,
        spill_parent: &Path,
    ) -> Result<Self> {
        Self::build_with_run(cable_ids, spill_parent, SORT_RUN_BYTES)
    }

    /// [`Self::build`] with a sort run of `run_bytes` (a test spills in many runs).
    pub fn build_with_run(
        cable_ids: impl IntoIterator<Item = Result<String>>,
        spill_parent: &Path,
        run_bytes: usize,
    ) -> Result<Self> {
        Ok(Self(StreamedLabelCodes::build(
            cable_ids
                .into_iter()
                .map(|id| id.map(|id| (LabelSubject::Cable, id))),
            MIN_CODE_CHARS,
            spill_parent,
            run_bytes,
        )?))
    }

    /// The codes of cables and assemblies: `(is_assembly, id)` of each, listed once.
    pub fn build_mixed(
        subjects: impl IntoIterator<Item = Result<(bool, String)>>,
        spill_parent: &Path,
    ) -> Result<Self> {
        Self::build_mixed_paths(
            |add| {
                for subject in subjects {
                    let (assembly, id) = subject?;
                    add(&id, assembly)?;
                }
                Ok(())
            },
            spill_parent,
        )
    }

    /// The codes of cable paths supplied directly by a traversal. Each path is fed to
    /// the spill sort before the traversal continues.
    pub fn build_mixed_paths(
        visit: impl FnOnce(&mut dyn FnMut(&str, bool) -> Result<()>) -> Result<()>,
        spill_parent: &Path,
    ) -> Result<Self> {
        Ok(Self(StreamedLabelCodes::build_from(
            |add| {
                visit(&mut |id, assembly| {
                    let kind = if assembly {
                        LabelSubject::Assembly
                    } else {
                        LabelSubject::Cable
                    };
                    add(kind, id)
                })
            },
            MIN_CODE_CHARS,
            spill_parent,
            SORT_RUN_BYTES,
        )?))
    }

    /// The printed label of the end `suffix` of the assembly `assembly_id`.
    pub fn assembly_label(&self, assembly_id: &str, suffix: &str) -> Result<String> {
        labels::label(&self.0.code(LabelSubject::Assembly, assembly_id), suffix)
    }

    fn code(&self, cable_id: &str) -> String {
        self.0.code(LabelSubject::Cable, cable_id)
    }

    /// The printed label of the end `suffix` (`A` or `B`) of the cable `cable_id`.
    pub fn label(&self, cable_id: &str, suffix: &str) -> Result<String> {
        labels::label(&self.code(cable_id), suffix)
    }
}

/// One row of `cable_schedule.csv` but its labels, which come from the cable's identity.
#[derive(Debug, Clone, Default)]
pub struct ScheduleRow {
    pub cable_id: String,
    pub a_device: String,
    pub a_port: String,
    pub b_device: String,
    pub b_port: String,
    pub connector_a: String,
    pub connector_b: String,
    pub strands: String,
    pub length_m: String,
    pub medium: String,
    pub a_rack: String,
    pub a_u: String,
    pub b_rack: String,
    pub b_u: String,
    pub a_faceplate: String,
    pub b_faceplate: String,
}

/// The cable length as the schedule prints it: metres, or `unknown (<reason>)` for an authored
/// unknown length (RT-ARCH-794).
pub fn length_text(length_m: Option<f64>, unknown: Option<&str>) -> String {
    match (length_m, unknown) {
        (Some(length), _) => length.to_string(),
        (None, Some(reason)) => format!("unknown ({reason})"),
        (None, None) => "unknown".to_owned(),
    }
}

/// A writer of `cable_schedule.csv` rows, header first.
pub struct ScheduleWriter<W: Write> {
    wtr: csv::Writer<W>,
    manufacturing: bool,
}

impl<W: Write> ScheduleWriter<W> {
    /// With `manufacturing`, the schedule of the manufacturing bundle: the first column is
    /// `manufactured_cable_id` and every row ends with the companion format.
    pub fn new(out: W, manufacturing: bool) -> Result<Self> {
        let mut wtr = csv::Writer::from_writer(out);
        let mut header = vec![
            if manufacturing {
                "manufactured_cable_id"
            } else {
                "cable_id"
            },
            "a_device",
            "a_port",
            "b_device",
            "b_port",
            "connector_a",
            "connector_b",
            "strands",
            "length_m",
            "medium",
        ];
        header.extend(fabric_model::cutsheet::CABLE_SCHEDULE_PROJECTION_ONLY_COLUMNS);
        if manufacturing {
            header.push("computwin_manufacturing_companion");
        }
        wtr.write_record(header)?;
        Ok(Self { wtr, manufacturing })
    }

    pub fn write(&mut self, row: &ScheduleRow, codes: &CableLabelCodes) -> Result<()> {
        let code = codes.code(&row.cable_id);
        let a_label = labels::label(&code, "A")?;
        let b_label = labels::label(&code, "B")?;
        let record = vec![
            row.cable_id.as_str(),
            row.a_device.as_str(),
            row.a_port.as_str(),
            row.b_device.as_str(),
            row.b_port.as_str(),
            row.connector_a.as_str(),
            row.connector_b.as_str(),
            row.strands.as_str(),
            row.length_m.as_str(),
            row.medium.as_str(),
            a_label.as_str(),
            b_label.as_str(),
            row.a_rack.as_str(),
            row.a_u.as_str(),
            row.b_rack.as_str(),
            row.b_u.as_str(),
            row.a_faceplate.as_str(),
            row.b_faceplate.as_str(),
        ];
        self.columns(record)
    }

    pub fn write_assembly_leg(&mut self, row: &[String; 18]) -> Result<()> {
        self.columns(row.iter().map(String::as_str).collect())
    }

    fn columns(&mut self, mut record: Vec<&str>) -> Result<()> {
        if self.manufacturing {
            record.push(crate::manufacturing::COMPANION_FORMAT);
        }
        self.wtr.write_record(record)?;
        Ok(())
    }

    pub fn finish(self) -> Result<W> {
        self.wtr
            .into_inner()
            .map_err(|error| anyhow::anyhow!("finalize the cable schedule: {error}"))
    }
}

/// A writer of `cable_labels.csv` rows, header first: the two labels of each cable.
pub struct LabelsWriter<W: Write> {
    wtr: csv::Writer<W>,
}

impl<W: Write> LabelsWriter<W> {
    pub fn new(out: W) -> Result<Self> {
        let mut wtr = csv::Writer::from_writer(out);
        wtr.write_record(["label", "kind", "id", "end", "device", "port", "rack", "u"])?;
        Ok(Self { wtr })
    }

    /// The `a` and `b` label rows of the cable `row` describes.
    pub fn write_cable(&mut self, row: &ScheduleRow, codes: &CableLabelCodes) -> Result<()> {
        let code = codes.code(&row.cable_id);
        for (end, suffix, device, port, rack, u) in [
            ("a", "A", &row.a_device, &row.a_port, &row.a_rack, &row.a_u),
            ("b", "B", &row.b_device, &row.b_port, &row.b_rack, &row.b_u),
        ] {
            self.wtr.write_record([
                labels::label(&code, suffix)?.as_str(),
                LabelSubject::Cable.as_str(),
                row.cable_id.as_str(),
                end,
                device.as_str(),
                port.as_str(),
                rack.as_str(),
                u.as_str(),
            ])?;
        }
        Ok(())
    }

    pub fn write_assembly(
        &mut self,
        assembly: &fabric_model::cable_assembly::CableAssemblyDef,
        codes: &CableLabelCodes,
        endpoint: impl Fn(&str) -> Result<crate::AssemblyPort>,
    ) -> Result<()> {
        use fabric_model::cable_assembly::AssemblyTermination;
        for (index, terminal) in assembly.terminals.iter().enumerate() {
            let port = match &terminal.termination {
                AssemblyTermination::Mated { bind_port, .. } => endpoint(bind_port)?,
                _ => crate::AssemblyPort::default(),
            };
            self.wtr.write_record([
                codes
                    .assembly_label(&assembly.id, &(index + 1).to_string())?
                    .as_str(),
                LabelSubject::Assembly.as_str(),
                &assembly.id,
                &terminal.id,
                &port.device,
                &port.port,
                &port.rack,
                &port.u,
            ])?;
        }
        Ok(())
    }

    pub fn finish(self) -> Result<W> {
        self.wtr
            .into_inner()
            .map_err(|error| anyhow::anyhow!("finalize the cable labels: {error}"))
    }
}
