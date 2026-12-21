//! `validated_materialized_bom.csv` from components that arrive in no order (RT-ARCH-1030).
//!
//! The file has one row per component and printed identity, by category and then by the natural
//! path order of the component (RT-ARCH-1035). A term model yields its components term by term and
//! placement by placement, so the rows go through the external sort and are written in order;
//! memory is one sort run.
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use crate::bom::{self, BomInstance, BomLine};
use crate::natural_key::natural_key;
use crate::spill::ExternalSorter;

/// How much of the rows one sort run holds.
const SORT_RUN_BYTES: usize = 64 << 20;

/// The rows of the validated BOM, collected through the external sort.
pub struct ValidatedBomRows {
    sorter: ExternalSorter,
    coverage: crate::BomCoverage,
}

impl ValidatedBomRows {
    /// Rows spill to a directory made inside `spill_parent`, removed with the value.
    pub fn new(spill_parent: &Path) -> Result<Self> {
        Self::with_run(spill_parent, SORT_RUN_BYTES)
    }

    /// [`Self::new`] with a sort run of `run_bytes` (a test spills in many runs).
    pub fn with_run(spill_parent: &Path, run_bytes: usize) -> Result<Self> {
        Ok(Self {
            sorter: ExternalSorter::new_in(spill_parent, run_bytes)?,
            coverage: crate::BomCoverage::default(),
        })
    }

    /// The purchasable items of one component: each becomes the rows of its category, its
    /// identities grouped as the flat file groups them.
    pub fn add_component(&mut self, component: &str, items: Vec<BomLine>) -> Result<()> {
        let mut by_category = BTreeMap::<String, Vec<BomInstance>>::new();
        for item in items {
            by_category
                .entry(item.category.clone())
                .or_default()
                .push(BomInstance::new(component, item)?);
        }
        for (category, instances) in by_category {
            for line in bom::bom_lines(&instances)? {
                let mut record = bom::bom_record(&line);
                record.insert(1, component.to_owned());
                let mut key = category.as_bytes().to_vec();
                key.push(0);
                key.extend(natural_key(component));
                key.push(0);
                key.extend(bom::identity_key(&line).into_bytes());
                key.push(0);
                let payload = serde_json::to_vec(&record)?;
                let key_len =
                    u32::try_from(key.len()).context("a validated BOM key is too long")?;
                key.extend(payload);
                key.extend(key_len.to_be_bytes());
                self.sorter.push(key)?;
                self.coverage.component_lines += 1;
                self.coverage.unbound_lines += usize::from(line.part.is_none());
            }
        }
        Ok(())
    }

    /// The rows counted by printable procurement identity, including every unbound line.
    pub fn coverage(&self) -> crate::BomCoverage {
        self.coverage
    }

    /// Write the file: the header, then every row in order.
    pub fn write<W: Write>(self, out: W) -> Result<W> {
        let mut wtr = csv::Writer::from_writer(out);
        let mut header = bom::BOM_COLUMNS.to_vec();
        header.insert(1, "component");
        wtr.write_record(&header)?;
        for record in self.sorter.finish()? {
            let record = record?;
            let (rest, len) = record.split_at(
                record
                    .len()
                    .checked_sub(4)
                    .context("a validated BOM record is malformed")?,
            );
            let key_len = u32::from_be_bytes(len.try_into().expect("four bytes")) as usize;
            let row: Vec<String> = serde_json::from_slice(&rest[key_len..])?;
            wtr.write_record(&row)?;
        }
        wtr.into_inner()
            .map_err(|error| anyhow::anyhow!("finalize the validated BOM: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rack_line(spec: &str, height_u: Option<u32>) -> BomLine {
        BomLine {
            category: "rack".into(),
            specification: Some(spec.into()),
            role: None,
            connector_a: None,
            connector_b: None,
            medium: None,
            strands: None,
            length_m: None,
            form_factor: None,
            capacity_bps: None,
            height_u,
            part: None,
            title: None,
            quantity: 1,
        }
    }

    #[test]
    fn validated_bom_rows_terminates_identity_key_before_payload() {
        let dir = tempfile::tempdir().unwrap();
        let mut rows = ValidatedBomRows::with_run(dir.path(), 64).unwrap();
        rows.add_component(
            "/racks[0]",
            vec![
                rack_line("spec~", Some(42)),
                rack_line("spec", Some(42)),
                rack_line("spec", Some(4)),
            ],
        )
        .unwrap();
        let csv = String::from_utf8(rows.write(Vec::new()).unwrap()).unwrap();
        let ordered: Vec<(String, String)> = csv::Reader::from_reader(csv.as_bytes())
            .records()
            .map(|r| {
                let r = r.unwrap();
                (r[3].to_owned(), r[19].to_owned())
            })
            .collect();
        assert_eq!(
            ordered,
            vec![
                ("spec".into(), "4".into()),
                ("spec".into(), "42".into()),
                ("spec~".into(), "42".into()),
            ]
        );
    }
}
