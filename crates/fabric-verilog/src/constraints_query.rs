//! The host side of the evaluator's query channel (RT-ARCH-1009).
//!
//! `constraints.tcl` cannot run the pattern automaton. A pattern query of the root scope is sent to
//! the host as one request record and answered by one reply record; the evaluator then holds only a
//! set id and a count. Requests (fields, after the evaluator's hex decoding):
//!
//! - `Q <kind> <mode> <pattern>`: `mode` is `glob` or `regexp`. Reply `R <set id> <count>`; the
//!   count is by counting over the set (never by listing). A bad pattern is `X <message>`.
//! - `E <set id> <from> <count>`: the paths of the set from the `from`th, at most `count` of them, in
//!   flat order (the byte order of the rendered paths). Reply `P <path>...`. The set's enumeration is
//!   a cursor, so a loop that walks a set in chunks costs the chunks it walks; a request that
//!   does not continue the cursor restarts it.
//!
//! `kind` is `cell`, `pin`, `net` or `port`; a pin, net or port path is the chain's rendered prefix, then
//! the member (`bus` or `bus[i]`), and a bus too wide to enumerate under the budget is an error.
use crate::constraints::BlockInventory;
use crate::constraints_paths::{Kind, NodeIter, PathSets};
use crate::constraints_pattern::Pattern;
use anyhow::{bail, Result};

struct Entry<'a> {
    sets: PathSets<'a>,
    kind: Kind,
    mode: crate::constraints::SetMode,
    pattern: String,
    cursor: Option<NodeIter>,
    position: u128,
}

/// The sets a root-scope evaluation has asked for.
pub struct QueryService<'a> {
    blocks: &'a BlockInventory,
    /// Bits one bus may enumerate in one query node (`constraint_pattern_bits`).
    bits: u64,
    entries: Vec<Entry<'a>>,
    /// Equal queries (kind, mode, pattern) are one set.
    known: std::collections::HashMap<(String, String, String), (usize, u128)>,
}

impl<'a> QueryService<'a> {
    pub fn new(blocks: &'a BlockInventory) -> Self {
        Self::with_bits(blocks, 1_000_000)
    }

    pub fn with_bits(blocks: &'a BlockInventory, bits: u64) -> Self {
        QueryService {
            blocks,
            bits,
            entries: Vec::new(),
            known: std::collections::HashMap::new(),
        }
    }

    /// Run a pattern query: its set id and how many cells it holds.
    pub fn query(&mut self, kind: &str, mode: &str, pattern: &str) -> Result<(usize, u128)> {
        let key = (kind.to_string(), mode.to_string(), pattern.to_string());
        if let Some(known) = self.known.get(&key) {
            return Ok(*known);
        }
        let made = self.make(kind, mode, pattern)?;
        self.known.insert(key, made);
        Ok(made)
    }

    fn make(&mut self, kind: &str, mode: &str, pattern: &str) -> Result<(usize, u128)> {
        let kind = match kind {
            "cell" => Kind::Cell,
            "pin" => Kind::Pin,
            "net" => Kind::Net,
            "port" => Kind::Port,
            other => bail!("a whole-design pattern query of {other} is not served"),
        };
        let (compiled, set_mode) = match mode {
            "glob" => (Pattern::glob(pattern)?, crate::constraints::SetMode::Glob),
            "regexp" => (
                Pattern::regexp(pattern)?,
                crate::constraints::SetMode::Regexp,
            ),
            other => bail!("unknown pattern mode {other}"),
        };
        let mut sets = PathSets::of_kind(self.blocks, compiled, kind, self.bits)?;
        let count = sets.len();
        let cursor = sets.iter();
        self.entries.push(Entry {
            sets,
            kind,
            mode: set_mode,
            pattern: pattern.to_string(),
            cursor,
            position: 0,
        });
        Ok((self.entries.len() - 1, count))
    }

    /// How many sets the evaluation made and how many nodes their path DAGs hold together.
    pub fn stats(&self) -> (usize, usize) {
        (
            self.entries.len(),
            self.entries.iter().map(|e| e.sets.node_count()).sum(),
        )
    }

    /// The named form of set `id` (its structural digest, mode and pattern; scope the top term).
    pub fn set_ref(&mut self, id: usize) -> Result<crate::constraints::SetRef> {
        use crate::constraints::SetRef;
        use fabric_design::constraints::ObjectKind;
        let Some(entry) = self.entries.get_mut(id) else {
            bail!("no set {id}");
        };
        Ok(SetRef {
            kind: match entry.kind {
                Kind::Cell => ObjectKind::Cell,
                Kind::Pin => ObjectKind::Pin,
                Kind::Net => ObjectKind::Net,
                Kind::Port => ObjectKind::Port,
            },
            digest: entry.sets.digest(),
            mode: entry.mode,
            pattern: entry.pattern.clone(),
            scope: self.blocks.top,
        })
    }

    /// Up to `count` paths of set `id` from the `from`th, in flat order.
    pub fn chunk(&mut self, id: usize, from: u128, count: usize) -> Result<Vec<String>> {
        let Some(entry) = self.entries.get_mut(id) else {
            bail!("no set {id}");
        };
        if from != entry.position {
            entry.cursor = entry.sets.iter();
            entry.position = 0;
        }
        let mut out = Vec::new();
        while entry.position < from {
            match entry.cursor.as_mut().and_then(|c| c.next(&entry.sets)) {
                Some(_) => entry.position += 1,
                None => return Ok(out),
            }
        }
        while out.len() < count {
            match entry.cursor.as_mut().and_then(|c| c.next(&entry.sets)) {
                Some((path, _, _)) => {
                    out.push(path);
                    entry.position += 1;
                }
                None => break,
            }
        }
        Ok(out)
    }

    /// Answer one request record.
    pub fn answer(&mut self, request: &[String]) -> Vec<String> {
        let reply = (|| -> Result<Vec<String>> {
            match request.first().map(String::as_str) {
                Some("Q") if request.len() == 4 => {
                    let (id, count) = self.query(&request[1], &request[2], &request[3])?;
                    Ok(vec!["R".into(), id.to_string(), count.to_string()])
                }
                Some("D") if request.len() == 2 => {
                    // The structural digest of set `id` and its first member in flat order.
                    let id: usize = request[1].parse()?;
                    let digest = self.set_ref(id)?.digest;
                    let first = self.chunk(id, 0, 1)?.into_iter().next().unwrap_or_default();
                    Ok(vec!["H".into(), digest, first])
                }
                Some("E") if request.len() == 4 => {
                    let paths = self.chunk(
                        request[1].parse()?,
                        request[2].parse()?,
                        request[3].parse()?,
                    )?;
                    let mut reply = vec!["P".to_string()];
                    reply.extend(paths);
                    Ok(reply)
                }
                _ => bail!("invalid evaluator query record"),
            }
        })();
        reply.unwrap_or_else(|e| vec!["X".into(), e.to_string()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constraints::BlockTermObjects;

    fn term(cells: Vec<(String, Option<u32>)>) -> BlockTermObjects {
        BlockTermObjects {
            label: String::new(),
            module: String::new(),
            cells,
            pins: Vec::new(),
            nets: Vec::new(),
            ports: Vec::new(),
        }
    }

    #[test]
    fn query_and_chunks_match_the_sorted_flat_listing() {
        let rack = term(vec![("gpu".into(), None), ("nic".into(), None)]);
        let hall = term(
            (0..12)
                .map(|r| (format!("rows[{r}]/row"), Some(2)))
                .collect(),
        );
        let blocks = BlockInventory {
            terms: vec![
                term(vec![("DC".into(), Some(1))]),
                term(vec![("HALL".into(), Some(3))]),
                rack,
                hall,
            ],
            top: 0,
            declared: Vec::new(),
        };
        // term 1 -> HALL -> term 3 (hall rows) -> term 2 (rack leaf cells)
        let mut service = QueryService::new(&blocks);
        let reply = service.answer(&["Q".into(), "cell".into(), "regexp".into(), "/gpu$".into()]);
        assert_eq!(reply, vec!["R", "0", "12"]);
        let mut all = Vec::new();
        let mut from = 0u128;
        loop {
            let reply = service.answer(&["E".into(), "0".into(), from.to_string(), "5".into()]);
            assert_eq!(reply[0], "P");
            if reply.len() == 1 {
                break;
            }
            from += (reply.len() - 1) as u128;
            all.extend_from_slice(&reply[1..]);
        }
        let mut expect: Vec<String> = (0..12)
            .map(|r| format!("DC/HALL/rows[{r}]/row/gpu"))
            .collect();
        expect.sort();
        assert_eq!(all, expect);
        // A request that does not continue the cursor restarts it.
        let again = service.answer(&["E".into(), "0".into(), "2".into(), "1".into()]);
        assert_eq!(again, vec!["P".to_string(), expect[2].clone()]);
        let bad = service.answer(&["Q".into(), "cell".into(), "regexp".into(), "(a)\\1".into()]);
        assert_eq!(bad[0], "X");
    }
}
