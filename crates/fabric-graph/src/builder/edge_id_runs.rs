//! Exact bounded-memory duplicate-EdgeId detection.
//!
//! `GraphBuilder` no longer keeps a resident `EdgeId -> row` map while rows
//! are lowered. At finish, after the CSR spill directory has been removed,
//! [`find_first_duplicate`] streams `edges/ids.bin` in fixed-size runs of
//! `(id, row)` records. Each run is sorted; when more than one run is needed,
//! runs are spilled and k-way merged. The pass reports the same witness a
//! resident map reported at insertion time: the earliest row whose id already
//! occurred, together with that id's first row. No hashing, sampling or
//! probabilistic filter participates in the decision.
//!
//! GraphIR keeps no persisted ID map: readers rebuild it from `edges/ids.bin`
//! (RT-ARCH-779).

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use rayon::slice::ParallelSliceMut;

use crate::error::{GraphError, Result};
use crate::ids::EdgeId;

/// Directory, relative to the graph output, holding spilled sort runs.
pub(super) const EDGE_ID_RUN_DIR: &str = "topology/edge-id-runs.tmp";
const RUN_RECORD_BYTES: usize = 12;

/// First repeated EdgeId in row order, with the row that first used it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DuplicateEdgeId {
    pub id: EdgeId,
    pub existing: u32,
    pub attempted: u32,
}

impl DuplicateEdgeId {
    /// The typed error, given each witness row's description. Equal
    /// descriptions mean the same edge was declared twice.
    pub(super) fn into_error(self, first: String, second: String) -> GraphError {
        GraphError::DuplicateEdgeId {
            id: self.id.raw(),
            first_row: self.existing,
            second_row: self.attempted,
            same_identity: first == second,
            first,
            second,
        }
    }
}

/// Observable resource use of one duplicate pass.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct EdgeIdPassStats {
    /// Largest number of `(id, row)` records resident at once.
    pub peak_records: usize,
    /// Number of sorted runs spilled to disk (zero for an in-memory pass).
    pub spilled_runs: usize,
}

/// Records arrive in ascending `(id, row)` order. For each id the first
/// record is its earliest row and the second is its earliest repeat; the
/// witness is the repeat with the smallest row across all ids.
#[derive(Default)]
struct DuplicateScan {
    previous: Option<u64>,
    first_row: u32,
    repeat_seen: bool,
    best: Option<DuplicateEdgeId>,
}

impl DuplicateScan {
    fn push(&mut self, id: u64, row: u32) {
        if self.previous == Some(id) {
            if !self.repeat_seen {
                self.repeat_seen = true;
                if self.best.is_none_or(|best| row < best.attempted) {
                    self.best = Some(DuplicateEdgeId {
                        id: EdgeId::from_raw(id),
                        existing: self.first_row,
                        attempted: row,
                    });
                }
            }
        } else {
            self.previous = Some(id);
            self.first_row = row;
            self.repeat_seen = false;
        }
    }
}

/// Removes the run directory on every exit path that does not reach the
/// explicit, error-checked cleanup.
struct RunDirGuard {
    path: PathBuf,
    armed: bool,
}

impl RunDirGuard {
    fn finish(mut self) -> Result<()> {
        self.armed = false;
        if self.path.exists() {
            fs::remove_dir_all(&self.path)?;
        }
        Ok(())
    }
}

impl Drop for RunDirGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn write_run(path: &Path, records: &[(u64, u32)]) -> Result<()> {
    let mut writer = BufWriter::with_capacity(1 << 20, File::create(path)?);
    let mut buf = [0u8; RUN_RECORD_BYTES];
    for &(id, row) in records {
        buf[..8].copy_from_slice(&id.to_le_bytes());
        buf[8..].copy_from_slice(&row.to_le_bytes());
        writer.write_all(&buf)?;
    }
    writer.flush()?;
    Ok(())
}

fn read_run_record(reader: &mut impl Read) -> Result<Option<(u64, u32)>> {
    let mut buf = [0u8; RUN_RECORD_BYTES];
    match reader.read_exact(&mut buf) {
        Ok(()) => Ok(Some((
            u64::from_le_bytes(buf[..8].try_into().expect("slice is 8 bytes")),
            u32::from_le_bytes(buf[8..].try_into().expect("slice is 4 bytes")),
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Exact first duplicate among the `edge_count` ids in `ids_path`, holding at
/// most `run_limit` records in memory.
///
/// `interrupt_after` exists for cancellation tests: production passes `None`.
pub(super) fn find_first_duplicate(
    output_dir: &Path,
    ids_path: &Path,
    edge_count: u32,
    run_limit: usize,
    interrupt_after: Option<usize>,
    stats: &mut EdgeIdPassStats,
) -> Result<Option<DuplicateEdgeId>> {
    let run_limit = run_limit.max(1);
    let total = edge_count as usize;
    let file = File::open(ids_path)?;
    let byte_len = file.metadata()?.len();
    if byte_len != (total as u64) * 8 {
        return Err(GraphError::BuilderError(format!(
            "edge id table holds {byte_len} bytes, expected {} for {total} rows",
            (total as u64) * 8
        )));
    }
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let mut records: Vec<(u64, u32)> = Vec::with_capacity(run_limit.min(total));
    let run_dir = output_dir.join(EDGE_ID_RUN_DIR);
    let guard = RunDirGuard {
        path: run_dir.clone(),
        armed: true,
    };
    let mut runs: Vec<PathBuf> = Vec::new();
    let mut word = [0u8; 8];
    for row in 0..edge_count {
        reader.read_exact(&mut word)?;
        records.push((u64::from_le_bytes(word), row));
        stats.peak_records = stats.peak_records.max(records.len());
        if records.len() == run_limit && row + 1 < edge_count {
            records.par_sort_unstable();
            fs::create_dir_all(&run_dir)?;
            let path = run_dir.join(format!("run-{:010}.bin", runs.len()));
            write_run(&path, &records)?;
            runs.push(path);
            records.clear();
        }
    }
    records.par_sort_unstable();

    let mut scan = DuplicateScan::default();
    if runs.is_empty() {
        for &(id, row) in &records {
            scan.push(id, row);
        }
        guard.finish()?;
        return Ok(scan.best);
    }

    // The final partial run stays in memory as one more merge source.
    stats.spilled_runs = runs.len();
    let mut readers = runs
        .iter()
        .map(|path| Ok(BufReader::with_capacity(1 << 16, File::open(path)?)))
        .collect::<Result<Vec<_>>>()?;
    let resident = readers.len();
    let mut resident_next = 0usize;
    let mut heap = BinaryHeap::with_capacity(readers.len() + 1);
    for (source, reader) in readers.iter_mut().enumerate() {
        if let Some((id, row)) = read_run_record(reader)? {
            heap.push(Reverse((id, row, source)));
        }
    }
    if let Some(&(id, row)) = records.first() {
        heap.push(Reverse((id, row, resident)));
        resident_next = 1;
    }
    let mut merged = 0usize;
    while let Some(Reverse((id, row, source))) = heap.pop() {
        if interrupt_after == Some(merged) {
            return Err(GraphError::BuilderError(format!(
                "injected edge-id merge interruption after {merged} records ({} runs on disk)",
                runs.len()
            )));
        }
        scan.push(id, row);
        merged += 1;
        let next = if source == resident {
            let next = records.get(resident_next).copied();
            resident_next += 1;
            next
        } else {
            read_run_record(&mut readers[source])?
        };
        if let Some((id, row)) = next {
            heap.push(Reverse((id, row, source)));
        }
    }
    drop(readers);
    if merged != total {
        return Err(GraphError::BuilderError(format!(
            "edge id merge observed {merged} records, expected {total}"
        )));
    }
    guard.finish()?;
    Ok(scan.best)
}
