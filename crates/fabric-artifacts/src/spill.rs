//! An external sort for records that do not fit in memory (RT-ARCH-1030).
//!
//! The artifacts that stream from the term model need two global facts about their rows: the rank
//! of a cable among those of its locale, and the prefix collisions of the label codes. Both come
//! from sorting every row's key, so the keys are spilled in sorted runs to a temporary directory
//! (removed when the sorter is dropped) and merged. Memory is one run, whatever the number of
//! records.
use anyhow::{Context, Result};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::PathBuf;

/// A sorter of byte-string records, ordered by their bytes.
pub(crate) struct ExternalSorter {
    dir: tempfile::TempDir,
    run_bytes: usize,
    buffer: Vec<Vec<u8>>,
    buffered: usize,
    runs: Vec<PathBuf>,
}

impl ExternalSorter {
    /// A sorter that holds at most about `run_bytes` of records in memory and spills to a
    /// directory made inside `parent` (the artifact's own disk, whatever TMPDIR is).
    pub(crate) fn new_in(parent: &std::path::Path, run_bytes: usize) -> Result<Self> {
        Ok(Self {
            dir: tempfile::Builder::new()
                .prefix("computwin-sort-")
                .tempdir_in(parent)
                .context("create the spill directory")?,
            run_bytes: run_bytes.max(1),
            buffer: Vec::new(),
            buffered: 0,
            runs: Vec::new(),
        })
    }

    pub(crate) fn push(&mut self, record: Vec<u8>) -> Result<()> {
        self.buffered += record.len() + 24;
        self.buffer.push(record);
        if self.buffered >= self.run_bytes {
            self.spill()?;
        }
        Ok(())
    }

    fn spill(&mut self) -> Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        self.buffer.sort_unstable();
        let path = self.dir.path().join(format!("run-{}", self.runs.len()));
        let mut out = BufWriter::new(File::create(&path).context("create a sorted run")?);
        for record in self.buffer.drain(..) {
            let len = u32::try_from(record.len()).context("a spilled record is over 4 GiB")?;
            out.write_all(&len.to_le_bytes())?;
            out.write_all(&record)?;
        }
        out.flush()?;
        self.runs.push(path);
        self.buffered = 0;
        Ok(())
    }

    /// The records in order. The spill directory lives as long as the returned merge.
    pub(crate) fn finish(mut self) -> Result<Merge> {
        self.spill()?;
        let mut readers = Vec::new();
        let mut heap = BinaryHeap::new();
        for (index, path) in self.runs.iter().enumerate() {
            let mut reader = BufReader::new(File::open(path).context("open a sorted run")?);
            if let Some(record) = read_record(&mut reader)? {
                heap.push(Reverse((record, index)));
            }
            readers.push(reader);
        }
        Ok(Merge {
            _dir: self.dir,
            readers,
            heap,
        })
    }
}

fn read_record(reader: &mut impl Read) -> Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match reader.read_exact(&mut len) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error).context("read a sorted run"),
    }
    let mut record = vec![0u8; u32::from_le_bytes(len) as usize];
    reader
        .read_exact(&mut record)
        .context("read a sorted run")?;
    Ok(Some(record))
}

/// The k-way merge of the sorted runs.
pub(crate) struct Merge {
    _dir: tempfile::TempDir,
    readers: Vec<BufReader<File>>,
    heap: BinaryHeap<Reverse<(Vec<u8>, usize)>>,
}

impl Iterator for Merge {
    type Item = Result<Vec<u8>>;

    fn next(&mut self) -> Option<Self::Item> {
        let Reverse((record, index)) = self.heap.pop()?;
        match read_record(&mut self.readers[index]) {
            Ok(Some(next)) => self.heap.push(Reverse((next, index))),
            Ok(None) => {}
            Err(error) => return Some(Err(error)),
        }
        Some(Ok(record))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_runs_merge_in_byte_order_and_the_directory_goes() {
        let mut sorter = ExternalSorter::new_in(&std::env::temp_dir(), 200).unwrap();
        let dir = sorter.dir.path().to_owned();
        let mut expected = Vec::new();
        for n in 0..500u32 {
            let record = format!("{:08}", (n * 7919) % 1000).into_bytes();
            expected.push(record.clone());
            sorter.push(record).unwrap();
        }
        expected.sort();
        let merge = sorter.finish().unwrap();
        assert!(merge.readers.len() > 5, "the records spilled in many runs");
        let merged: Vec<Vec<u8>> = merge.map(|record| record.unwrap()).collect();
        assert_eq!(merged, expected);
        assert!(!dir.exists(), "the spill directory is removed");
    }
}
