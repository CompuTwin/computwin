//! The term graph (RT-ARCH-1008): what `model.sqlite` stores, per term and never per placement,
//! for the readers of the term model: the local graph of each term, the name index, the quotient
//! of its subtree (parts), the hub quotient, the counts by kind and tier, and a place for the
//! facts of the folds (`LatencyBounds`, hop bounds).
//!
//! Every table is derived, so it is outside the model id and inside the file digest of the seal,
//! like `checks`; `graph_meta` holds the derivation (`generator`) and one digest per table.
//! The rows are relative to their term: an end of an edge is an own vertex or `(cell path,
//! vertex)`, a part is made of runs over the cells of the term, and nothing is listed per
//! placement.
use std::collections::BTreeMap;

use fabric_model::normalized::{Model, TermKey};

pub mod analyze;
pub mod cable_impact;
pub mod cable_modes;
pub mod cable_runs;
pub(crate) mod chain_rows;
pub mod chains;
pub mod classes;
pub mod connectivity;
pub mod connectivity_joint;
pub mod derive;
pub mod direct_lengths;
pub mod failure_checks;
#[cfg(feature = "verilog")]
pub mod folds;
mod hierarchy_context;
pub mod internal;
pub mod local_graph;
pub(crate) mod network;
pub(crate) mod nic_coverage;
pub mod physical_cuts;
pub mod physical_hops;
pub mod route_ranges;
pub mod runs;
pub mod trace_evidence;
pub mod vertex_order;
pub use derive::{closed_families_of, derive, derive_with_chains, hold_to_derivation};
pub use hierarchy_context::definitions::{hierarchy_definitions, hierarchy_inspection};
pub use hierarchy_context::inspect_checks::check_hierarchy_definitions;
pub use hierarchy_context::stream::prepare_hierarchy_context;
pub use network::{
    connected_inferred_saved_nics, connected_saved_nic_graph, connected_saved_nics,
    inferred_nics_without_peers, saved_direct_port_invariants,
};

/// A stage line (`A2C_PROFILE ...`) when `COMPUTWIN_STAGE_TIMING` is set: seconds since `since`
/// and the process's resident and peak resident memory (Linux `/proc/self/status`).
pub fn stage_mark(what: &str, since: std::time::Instant) {
    if std::env::var_os("COMPUTWIN_STAGE_TIMING").is_none() {
        return;
    }
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb = |key: &str| -> u64 {
        status
            .lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    };
    eprintln!(
        "A2C_PROFILE {what}: {:.2} s, rss {} MiB, hwm {} MiB",
        since.elapsed().as_secs_f64(),
        kb("VmRSS:") / 1024,
        kb("VmHWM:") / 1024
    );
}

/// The derivation that wrote the tables, in `graph_meta.generator`; edited in place when the
/// derivation changes (the format stays v1).
pub const GENERATOR: &str = "graph.v1";

/// One column value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Val {
    Null,
    Int(i64),
    Text(String),
}

impl Val {
    pub fn text(s: impl Into<String>) -> Self {
        Val::Text(s.into())
    }
}

/// A table of the graph: its columns and how many leading columns are the primary key. A column
/// named `term` (always first) must name a term of the model.
#[derive(Debug, Clone, Copy)]
pub struct GraphTable {
    pub name: &'static str,
    pub cols: &'static [&'static str],
    pub key: usize,
}

/// The tables, in the order their digests are recorded.
pub const TABLES: &[GraphTable] = &[
    // The member terminals of the reachability domains, as boxes of cells below the declaring term
    // (RT-ARCH-1037): one row per box, never per instance or member. domain: the class index of the
    // build's DomainSet. path / last: the first and last cell index of each level, joined by "/"
    // (equal numbers of components; "" for a terminal of the term itself); the members are the
    // product of the ranges. pin / pin_last: the face pin range (-1 when the terminal is no face).
    // kind: 0 required endpoint.
    GraphTable {
        name: "tg_domain",
        cols: &[
            "term", "domain", "ord", "kind", "class", "path", "last", "pin", "pin_last", "weight",
            "protocol",
        ],
        key: 3,
    },
    // Devices a term places itself, as runs: cells `idx .. idx + n` (consecutive) place a part of
    // this kind, specification, port count and shape. The names are the cells table's.
    GraphTable {
        name: "tg_device",
        cols: &["term", "idx", "n", "kind", "spec", "ports", "shape"],
        key: 2,
    },
    // Own vertices in the flat lowering's emission order. kind: port | forwarding | internal.
    GraphTable {
        name: "tg_vertex",
        cols: &["term", "idx", "kind", "device", "pin", "tier", "flags"],
        key: 2,
    },
    // Edges the term's own rows make, as runs (`runs.rs`: base row, count, steps per numeric
    // column, optional second dimension). kind: forwarding | internal_link | cable | exit. An end
    // path is empty for an own vertex, else the cell indices ("3/0") down to a descendant's vertex.
    GraphTable {
        name: "tg_edge",
        cols: runs::EDGE_COLS,
        key: 2,
    },
    // The closed links of the design at the term each closes in, as runs of families (`chains.rs`,
    // `runs::CHAIN_COLS`): item (i, j) of a row has unit key `link + l_step*i + l_outer*j`, lane
    // `lane + ln_step*i + ln_outer*j` and ends stepped like an edge's. When a family has
    // independent higher-rank axes, `n` instead holds dimensions and affine coefficients
    // (`runs::ChainAxes`). The cable cells of a unit are the `link` rows of `tg_name`.
    GraphTable {
        name: "tg_chain",
        cols: runs::CHAIN_COLS,
        // (term, link, lane, a_path, a_pin): the units of aligned families share a link and a lane
        // base, their first links differ in the end.
        key: 5,
    },
    // The name index: a local name to cell | device | vertex and its index.
    GraphTable {
        name: "tg_name",
        cols: runs::NAME_COLS,
        key: 2,
    },
    // The quotient: one row per connected component of the term's subtree graph.
    GraphTable {
        name: "tg_part",
        cols: &[
            "term",
            "idx",
            "vertices",
            "forwarding",
            "hubs",
            "terminals",
            "cables",
            "internal_links",
            "switching",
            "closed",
        ],
        key: 2,
    },
    // What a part is made of: runs over cells of one child term and the child part they take,
    // and runs of own vertices.
    GraphTable {
        name: "tg_part_member",
        cols: &[
            "term",
            "part",
            "ord",
            "cell_lo",
            "cell_hi",
            "child_part",
            "vertex_lo",
            "vertex_hi",
        ],
        key: 3,
    },
    // The ports of a part still free to be cabled above, in the same run form.
    GraphTable {
        name: "tg_free",
        cols: &[
            "term",
            "part",
            "ord",
            "cell_lo",
            "cell_hi",
            "child_part",
            "vertex_lo",
            "vertex_hi",
        ],
        key: 3,
    },
    // Labels a part carries: switch node paths, bridge labels (relative to the term).
    GraphTable {
        name: "tg_part_label",
        cols: &["term", "part", "kind", "label"],
        key: 4,
    },
    // The closed-link classes of the design as runs over their ranks (`runs::LINK_COLS`): a class
    // is the signature (end terms and pins, the part types and pins of its steps) and its strands.
    // No term column. Ranks follow the structure of the signature, not interning order.
    GraphTable {
        name: "tg_link",
        cols: runs::LINK_COLS,
        key: 1,
    },
    // The classes that close in a term, per placement of the term, as runs (`runs::CLOSED_COLS`).
    GraphTable {
        name: "tg_closed",
        cols: runs::CLOSED_COLS,
        key: 2,
    },
    GraphTable {
        name: "tg_site",
        cols: &["term", "cell_lo", "cell_hi", "base", "sites"],
        key: 2,
    },
    // The configured mode and rate of each cable step of a closed-path class (`link_configurations`
    // of the flat model, RT-ARCH-1046): the step counts the cable steps of the class in order.
    // The mode of each run of distinct cable cells of a term (`link_configurations` of the flat
    // model, RT-ARCH-1046): `run` numbers the term's runs (`cable_runs::cable_cell_runs`), `ty`
    // is the cable type. Fixed-mode runs use the declaring term's local cable cells, numbered
    // after any route-dependent runs. `cells` counts the cables per placement, and `path` is the
    // cell path as affine columns of the run's box (canonical JSON).
    GraphTable {
        name: "tg_cable_mode",
        cols: &["term", "run", "ty", "mode", "rate_bps", "cells", "path"],
        key: 2,
    },
    // The mode of the cables of a type that no closed path crosses (a cable none of whose lanes
    // closes): one row per such type.
    GraphTable {
        name: "tg_cable_free",
        cols: &["ty", "mode", "rate_bps"],
        key: 1,
    },
    // The internal links and conductors of the internal topologies a term holds (RT-ARCH-1003,
    // RT-ARCH-1029), per owner type and never per placement, as runs (`internal::LINK_COLS`): a
    // run is `n` links whose name, ends and facts differ only by one number each, with the step.
    // what: link | net | conductor. A name is relative to its owner (the term itself: "").
    GraphTable {
        name: "tg_internal_link",
        cols: internal::LINK_COLS,
        key: 4,
    },
    // Counts below one placement of the term by kind and tier ("" for no tier).
    GraphTable {
        name: "tg_count",
        cols: &["term", "what", "tier", "n"],
        key: 3,
    },
    // A per-term fact of a fold, canonical JSON: `latency_bounds`, `hop_bounds`.
    GraphTable {
        name: "term_fact",
        cols: &["term", "name", "value"],
        key: 2,
    },
];

/// The stored graph facts of a model: rows per table of [`TABLES`], in any order (the writer
/// sorts by key).
#[derive(Debug, Clone, Default)]
pub struct TermGraphs {
    pub(crate) tables: BTreeMap<String, Vec<Vec<Val>>>,
    produced_chains: Option<std::sync::Arc<chain_rows::PackedChainRows>>,
}

impl PartialEq for TermGraphs {
    fn eq(&self, other: &Self) -> bool {
        self.table_names().eq(other.table_names())
            && self
                .table_names()
                .all(|table| self.raw(table) == other.raw(table))
    }
}

/// The tables whose rows are packed runs (`runs.rs`, `chains.rs`, `internal.rs`): one row states
/// many items, by steps over its numeric columns. A reader never indexes their columns by
/// position and never counts their rows as items: it reads a row by column name through
/// [`PackedRow`] and expands it with the unpackers of `runs.rs`. [`TermGraphs::rows`] refuses
/// them by name, so a reader that forgets that fails at its first call, never with a wrong answer.
pub const PACKED: &[&str] = &[
    "tg_edge",
    "tg_chain",
    "tg_name",
    "tg_link",
    "tg_closed",
    "tg_internal_link",
];

impl TermGraphs {
    /// Add a row to `table`; the arity is checked when the model is written.
    pub fn push(&mut self, table: &str, row: Vec<Val>) {
        self.load_rows_for_mutation(table);
        self.tables.entry(table.to_owned()).or_default().push(row);
    }

    /// Move owned rows into the table without reallocating the row buffers.
    fn append_rows(&mut self, table: &str, mut rows: Vec<Vec<Val>>) {
        if rows.is_empty() {
            return;
        }
        self.load_rows_for_mutation(table);
        if let Some(kept) = self.tables.get_mut(table) {
            kept.append(&mut rows);
        } else {
            self.tables.insert(table.to_owned(), rows);
        }
    }

    /// The rows of a table that holds one item per row. Panics for a packed table ([`PACKED`]):
    /// read those with [`TermGraphs::packed`].
    pub fn rows(&self, table: &str) -> &[Vec<Val>] {
        assert!(
            !PACKED.contains(&table),
            "{table} holds packed runs: read it with TermGraphs::packed and the unpackers of runs.rs, never by column position"
        );
        self.raw(table)
    }

    /// The stored rows of any table, for the writer and the unpackers of this module.
    pub(crate) fn raw(&self, table: &str) -> &[Vec<Val>] {
        if table == "tg_chain" {
            if let Some(chains) = &self.produced_chains {
                return chains.rows();
            }
        }
        self.tables.get(table).map(Vec::as_slice).unwrap_or(&[])
    }

    #[cfg(all(test, feature = "verilog"))]
    pub(crate) fn retain_produced_chains(&mut self, chains: chain_rows::PackedChainRows) {
        self.tables.insert("tg_chain".to_owned(), Vec::new());
        self.produced_chains = Some(std::sync::Arc::new(chains));
    }

    pub(crate) fn produced_chains(&self) -> Option<&chain_rows::PackedChainRows> {
        self.produced_chains.as_deref()
    }

    fn load_rows_for_mutation(&mut self, table: &str) {
        if table == "tg_chain" {
            if let Some(chains) = self.produced_chains.take() {
                let rows = match std::sync::Arc::try_unwrap(chains) {
                    Ok(chains) => chains.into_rows(),
                    Err(shared) => shared.rows_for_mutation(),
                };
                self.tables.insert("tg_chain".to_owned(), rows);
            }
        }
    }

    /// The primary key of every stored row of `table` (any table, packed or not): the leading
    /// columns the store keys it by.
    pub fn row_keys(&self, table: &str) -> impl Iterator<Item = &[Val]> {
        let key = TABLES
            .iter()
            .find(|t| t.name == table)
            .unwrap_or_else(|| panic!("{table} is not a term graph table"))
            .key;
        self.raw(table).iter().map(move |row| &row[..key])
    }

    /// How many rows `table` stores (the count of rows, never of the items they state).
    pub fn row_count(&self, table: &str) -> usize {
        if table == "tg_chain" {
            if let Some(chains) = &self.produced_chains {
                return chains.len();
            }
        }
        self.raw(table).len()
    }

    /// The rows of a packed table, each readable by column name only.
    pub fn packed(&self, table: &str) -> PackedRows<'_> {
        let def = TABLES
            .iter()
            .find(|t| t.name == table && PACKED.contains(&t.name))
            .unwrap_or_else(|| panic!("{table} is not a packed table"));
        let rows = match (def.name, &self.produced_chains) {
            ("tg_chain", Some(chains)) => PackedStorage::Produced(chains),
            _ => PackedStorage::Values(self.raw(table)),
        };
        PackedRows {
            table: def.name,
            cols: def.cols,
            rows,
        }
    }

    /// The rows of any table, mutable, for tests that tamper with a stored graph.
    pub fn tamper_rows_mut(&mut self, table: &str) -> &mut Vec<Vec<Val>> {
        self.load_rows_for_mutation(table);
        self.tables.entry(table.to_owned()).or_default()
    }

    /// A copy of every table's rows, for tests that compare two graphs whole.
    pub fn snapshot(&self) -> BTreeMap<String, Vec<Vec<Val>>> {
        self.table_names()
            .map(|table| (table.to_owned(), self.raw(table).to_vec()))
            .collect()
    }

    /// The certificate binding for the graph tables in name order, with rows in canonical order.
    pub fn certificate_digest(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        for name in self.table_names() {
            if name == "tg_chain" {
                if let Some(chains) = self.produced_chains() {
                    let mut rows: Vec<_> = chains.views().collect();
                    rows.sort_unstable_by(|a, b| a.fields().cmp(b.fields()));
                    digest_table(&mut hash, name, rows.into_iter());
                    continue;
                }
            }
            let mut rows: Vec<&Vec<Val>> = self.raw(name).iter().collect();
            rows.sort();
            digest_table(&mut hash, name, rows.into_iter());
        }
        format!("{:x}", hash.finalize())
    }

    /// Sort the rows of every table (the order the store reads them back in).
    pub fn sort_all_rows(&mut self) {
        if self.produced_chains.is_some() {
            self.load_rows_for_mutation("tg_chain");
        }
        self.tables.values_mut().for_each(|rows| rows.sort());
    }

    /// The names of the tables that hold rows.
    pub fn table_names(&self) -> impl Iterator<Item = &str> {
        self.tables.keys().map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.produced_chains.is_none() && self.tables.values().all(Vec::is_empty)
    }

    /// Store the fact `name` of `term` (`latency_bounds`, `hop_bounds`) as canonical JSON text.
    pub fn set_term_fact(&mut self, term: i64, name: &str, canonical_json: String) {
        self.push(
            "term_fact",
            vec![Val::Int(term), Val::text(name), Val::Text(canonical_json)],
        );
    }

    /// The fact `name` of `term`, if stored.
    pub fn term_fact(&self, term: i64, name: &str) -> Option<&str> {
        self.rows("term_fact")
            .iter()
            .find_map(|r| match (&r[0], &r[1], &r[2]) {
                (Val::Int(t), Val::Text(n), Val::Text(v)) if *t == term && n == name => {
                    Some(v.as_str())
                }
                _ => None,
            })
    }
}

fn digest_table(
    hash: &mut sha2::Sha256,
    name: &str,
    rows: impl ExactSizeIterator<Item = impl std::fmt::Debug>,
) {
    use sha2::Digest;
    hash.update((name.len() as u64).to_le_bytes());
    hash.update(name.as_bytes());
    hash.update((rows.len() as u64).to_le_bytes());
    for row in rows {
        let text = format!("{row:?}");
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    }
}

#[derive(Clone, Copy)]
enum PackedStorage<'a> {
    Values(&'a [Vec<Val>]),
    Produced(&'a chain_rows::PackedChainRows),
}

/// The rows of one packed table ([`PACKED`]).
#[derive(Clone, Copy)]
pub struct PackedRows<'a> {
    table: &'static str,
    cols: &'static [&'static str],
    rows: PackedStorage<'a>,
}

impl<'a> PackedRows<'a> {
    /// How many rows are stored (runs, not the items they state).
    pub fn len(&self) -> usize {
        match self.rows {
            PackedStorage::Values(rows) => rows.len(),
            PackedStorage::Produced(chains) => chains.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = PackedRow<'a>> + '_ {
        self.range(0..self.len())
    }

    fn range(&self, range: std::ops::Range<usize>) -> impl Iterator<Item = PackedRow<'a>> + '_ {
        use chain_rows::ChainRowRef;
        use rayon::iter::Either;
        let (table, cols) = (self.table, self.cols);
        let rows = match self.rows {
            PackedStorage::Produced(chains) => {
                Either::Left(range.map(move |index| ChainRowRef::Packed(chains, index)))
            }
            PackedStorage::Values(rows) => {
                Either::Right(rows[range].iter().map(|row| ChainRowRef::Values(row)))
            }
        };
        rows.map(move |row| PackedRow { table, cols, row })
    }
}

/// One row of a packed table, read by column name: a name that is not a column of the table
/// panics naming both, and a value of the wrong type is an error naming the column.
#[derive(Clone, Copy)]
pub struct PackedRow<'a> {
    table: &'static str,
    cols: &'static [&'static str],
    row: chain_rows::ChainRowRef<'a>,
}

impl<'a> PackedRow<'a> {
    pub fn val(&self, col: &str) -> &'a Val {
        let at = self
            .cols
            .iter()
            .position(|c| *c == col)
            .unwrap_or_else(|| panic!("{} has no column {col}", self.table));
        self.row.field(at)
    }

    pub fn int(&self, col: &str) -> anyhow::Result<i64> {
        match self.val(col) {
            Val::Int(n) => Ok(*n),
            other => anyhow::bail!("{}.{col} is not an integer: {other:?}", self.table),
        }
    }

    pub fn text(&self, col: &str) -> anyhow::Result<&'a str> {
        match self.val(col) {
            Val::Text(t) => Ok(t),
            other => anyhow::bail!("{}.{col} is not text: {other:?}", self.table),
        }
    }

    /// The whole row, for the unpackers of this module.
    fn raw(&self) -> std::borrow::Cow<'a, [Val]> {
        match self.row {
            chain_rows::ChainRowRef::Values(row) => std::borrow::Cow::Borrowed(row),
            row => std::borrow::Cow::Owned(row.fields().cloned().collect()),
        }
    }

    /// The named columns of the row, copied in the order asked (for tests that rebuild a row).
    pub fn values(&self, cols: &[&str]) -> Vec<Val> {
        cols.iter().map(|c| self.val(c).clone()).collect()
    }

    /// The edges of a `tg_edge` row, one eight-column row per edge (`runs::unpack_edge_row`).
    pub fn edge_items(&self) -> Vec<Vec<Val>> {
        assert_eq!(self.table, "tg_edge", "{} is not tg_edge", self.table);
        runs::unpack_edge_row(&self.raw())
    }

    /// The chains of a `tg_chain` row: `[link, lane, a_path, a_pin, b_path, b_pin]` per chain.
    pub fn chain_items(&self) -> Vec<[Val; 6]> {
        assert_eq!(self.table, "tg_chain", "{} is not tg_chain", self.table);
        runs::unpack_chain_row(&self.raw())
    }

    /// The number of closed lanes represented by a `tg_chain` row (including multi-axis runs).
    pub fn chain_count(&self) -> anyhow::Result<u128> {
        anyhow::ensure!(self.table == "tg_chain", "{} is not tg_chain", self.table);
        runs::chain_row_count(
            self.val("n"),
            self.val("outer"),
            self.val("a_path"),
            self.val("b_path"),
        )
    }

    /// The names of a `tg_name` row: `(cell path, unit key)` per name.
    pub fn name_items(&self) -> Vec<(Vec<i64>, i64)> {
        assert_eq!(self.table, "tg_name", "{} is not tg_name", self.table);
        runs::unpack_name_fields(|column| self.row.field(column))
    }

    /// The number of items represented by a `tg_name` row (including multi-axis link runs).
    pub fn name_count(&self) -> anyhow::Result<u128> {
        anyhow::ensure!(self.table == "tg_name", "{} is not tg_name", self.table);
        runs::name_row_count(self.val("n"), self.val("outer"), self.val("path"))
    }

    /// The links and conductors of a `tg_internal_link` row (`internal::unpack_links`).
    pub fn internal_link_items(&self) -> anyhow::Result<Vec<internal::LinkFact>> {
        anyhow::ensure!(
            self.table == "tg_internal_link",
            "{} is not tg_internal_link",
            self.table
        );
        internal::unpack_links(&self.raw())
    }

    /// The items of a `tg_closed` row: `(term, class rank, closed count)` per item.
    pub fn closed_items(&self) -> anyhow::Result<Vec<(i64, i64, i64)>> {
        anyhow::ensure!(self.table == "tg_closed", "{} is not tg_closed", self.table);
        let term = self.int("term")?;
        Ok(runs::unpack_closed_row(&self.raw())
            .into_iter()
            .map(|(class, count)| (term, class, count))
            .collect())
    }

    /// The classes of a `tg_link` row: `(rank, numbers, strands)` per class.
    pub fn link_items(&self) -> anyhow::Result<Vec<(i64, Vec<i64>, i64)>> {
        anyhow::ensure!(self.table == "tg_link", "{} is not tg_link", self.table);
        Ok(runs::unpack_link_row(&self.raw()))
    }
}

/// The DDL of the tables: untyped columns, the key as a `WITHOUT ROWID` primary key.
pub fn ddl() -> String {
    TABLES
        .iter()
        .map(|t| {
            format!(
                "CREATE TABLE {} ({}, PRIMARY KEY ({})) WITHOUT ROWID;\n",
                t.name,
                t.cols.join(", "),
                t.cols[..t.key].join(", ")
            )
        })
        .collect::<String>()
        + "CREATE TABLE graph_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;\n"
}

/// A configured cable of the flat model's `link_configurations`, folded per (mode, rate, length):
/// `cables` of them in the whole design.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ConfiguredClass {
    pub mode: String,
    pub rate_bps: Option<u64>,
    pub length_nm: Option<u64>,
    pub cables: u128,
}

/// The cables of each type by their `Cables` rows, by placement: every cable of the design.
pub fn cable_totals(model: &Model) -> anyhow::Result<BTreeMap<u32, u128>> {
    cable_totals_with(model, &cable_placement_counts(model))
}

/// Cable declarations and closed route families belong to their structural owner.
/// A placement variant shares that wiring and its weight still counts there.
pub(crate) fn cable_placement_counts(model: &Model) -> BTreeMap<TermKey, u128> {
    let mut counts = BTreeMap::new();
    for (&term, &weight) in &model.placement_counts {
        let owner = model
            .terms
            .get(&term)
            .and_then(|ty| ty.variant_of)
            .unwrap_or(term);
        *counts.entry(owner).or_default() += weight;
    }
    counts
}

fn cable_totals_with(
    model: &Model,
    placements: &BTreeMap<TermKey, u128>,
) -> anyhow::Result<BTreeMap<u32, u128>> {
    use anyhow::Context;
    let mut out: BTreeMap<u32, u128> = BTreeMap::new();
    for (key, row) in model
        .rows
        .iter()
        .filter(|(k, _)| k.table == fabric_model::normalized::Table::Cables)
    {
        let cell = row["cell"].as_u64().context("a cable row cell")? as usize;
        let child = model
            .cells_of(key.term)
            .get(cell)
            .context("a cable row names an unknown cell")?
            .child;
        *out.entry(child.0).or_default() += placements.get(&key.term).copied().unwrap_or(0);
    }
    Ok(out)
}

/// Configured cable classes from the layout admitted by the archive reader.
/// In term archives these come from stored runs of cable cells (`tg_cable_mode`): the cables of each
/// run (per placement of its term) take the run's mode, and the cables no closed path crosses are
/// the `Cables` rows of the type less the cables of its runs, with the mode of `tg_cable_free`.
pub fn link_configurations(
    stored: &crate::model_store::StoredModel,
) -> anyhow::Result<Vec<ConfiguredClass>> {
    use anyhow::Context;
    if stored.is_physical() {
        return crate::model_store::physical::configured_cables(stored);
    }
    let model = &stored.model;
    let placements = cable_placement_counts(model);
    let int = |v: &Val| match v {
        Val::Int(n) => Ok(*n),
        other => anyhow::bail!("{other:?} is not an integer"),
    };
    let rate_of = |v: &Val| match v {
        Val::Int(r) => Some(*r as u64),
        _ => None,
    };
    let mut counted: BTreeMap<(u32, String, Option<u64>), u128> = BTreeMap::new();
    for row in stored.graph.rows("tg_cable_mode") {
        let (Val::Text(mode), term, ty) = (&row[3], int(&row[0])?, int(&row[2])? as u32) else {
            anyhow::bail!("a cable mode is not text");
        };
        let cables =
            int(&row[5])? as u128 * placements.get(&TermKey(term as u32)).copied().unwrap_or(0);
        *counted
            .entry((ty, mode.clone(), rate_of(&row[4])))
            .or_default() += cables;
    }
    let free: BTreeMap<u32, (String, Option<u64>)> = stored
        .graph
        .rows("tg_cable_free")
        .iter()
        .map(|row| {
            let Val::Text(mode) = &row[1] else {
                anyhow::bail!("a cable mode is not text");
            };
            Ok((int(&row[0])? as u32, (mode.clone(), rate_of(&row[2]))))
        })
        .collect::<anyhow::Result<_>>()?;
    finish_configured_classes(model, &placements, counted, |ty| {
        free.get(&ty)
            .cloned()
            .with_context(|| format!("cable type {ty} has unconnected cables and no stored mode"))
    })
}

pub(crate) fn finish_configured_classes(
    model: &Model,
    placements: &BTreeMap<TermKey, u128>,
    mut counted: BTreeMap<(u32, String, Option<u64>), u128>,
    mut remaining_mode: impl FnMut(u32) -> anyhow::Result<(String, Option<u64>)>,
) -> anyhow::Result<Vec<ConfiguredClass>> {
    use anyhow::Context;
    use fabric_model::normalized::{RowKey, Table};
    let mut connected = BTreeMap::new();
    for ((ty, _, _), count) in &counted {
        let n = connected.entry(*ty).or_insert(0u128);
        *n = n
            .checked_add(*count)
            .context("configured cable count overflow")?;
    }
    for (ty, total) in cable_totals_with(model, placements)? {
        let have = connected.remove(&ty).unwrap_or(0);
        anyhow::ensure!(
            have <= total,
            "cable type {ty}: {have} cables on closed paths, {total} in the model"
        );
        if have < total {
            let (mode, rate) = remaining_mode(ty)?;
            *counted.entry((ty, mode, rate)).or_default() += total - have;
        }
    }
    anyhow::ensure!(
        connected.is_empty(),
        "configured cables have no physical declaration"
    );
    let mut out: BTreeMap<(String, Option<u64>, Option<u64>), u128> = BTreeMap::new();
    for ((ty, mode, rate), cables) in counted {
        let length = model
            .rows
            .get(&RowKey {
                term: TermKey(ty),
                table: Table::CableTypes,
                key: String::new(),
            })
            .and_then(|r| r["length_nm"].as_u64());
        *out.entry((mode, rate, length)).or_default() += cables;
    }
    Ok(out
        .into_iter()
        .map(|((mode, rate_bps, length_nm), cables)| ConfiguredClass {
            mode,
            rate_bps,
            length_nm,
            cables,
        })
        .collect())
}

/// The flat keys whose stored form is a root producer fact named as the flat key
/// (`model_store`: NAMING RULE), read as stored.
const STORED_AS_PRODUCER_FACT: &[&str] = &[
    "bandwidth_constraints",
    "constrained_net_cables",
    crate::build::scoped::evaluation_capture::FACT,
    "constraints",
    "device_preference_assessments",
    "evidence",
    "hierarchy_context",
    "hop_constraints",
    "isolation_constraints",
    "isolation_encoding",
    "latency_bounds",
    crate::model_store::LINK_REQUESTS_FACT,
    "optical_budgets",
    "physical_route_context",
    crate::build::power_membership::FACT,
    "power_budgets",
    "preference_assessments",
    "resolution",
    "resolution_encoding",
];

/// The flat keys stored as a per-term fact (`term_fact` rows named as the flat key), in the
/// producer's own per-class form.
const STORED_AS_TERM_FACT: &[&str] = &["service_bindings"];

fn has_constrained_net_bindings(stored: &crate::model_store::StoredModel) -> bool {
    stored.graph.rows("term_fact").iter().any(|row| {
        matches!(&row[1], Val::Text(name) if name == crate::build::scoped::net_bindings::FACT)
    })
}

fn has_ranked_constraint_capture(stored: &crate::model_store::StoredModel) -> bool {
    use crate::build::scoped::evaluation_capture::FACT;

    let Some(capture) = stored.producer.get(FACT) else {
        return false;
    };
    let Some(objectives) = stored
        .producer
        .get("resolution")
        .and_then(|resolution| resolution["objectives"].as_array())
    else {
        return false;
    };
    let named_ports = match objectives.as_slice() {
        [objective] => objective == "RT_PREFERRED_PORT",
        [a, b] => a
            .as_str()
            .zip(b.as_str())
            .is_some_and(|(a, b)| crate::build::port_pools::port_mode_objectives(&[a, b])),
        _ => false,
    };
    !objectives.is_empty()
        && capture["blocks"].as_object().is_some_and(|blocks| {
            named_ports || blocks.values().all(|scope| scope["placements"] == "1")
        })
}

/// The flat producer-fact keys with source data in a term model (RT-ARCH-1046), sorted.
/// [`producer_fact`] checks whether the saved fixed-route classes cover the complete pin map.
pub fn producer_fact_keys(stored: &crate::model_store::StoredModel) -> Vec<String> {
    let mut keys: Vec<String> = STORED_AS_PRODUCER_FACT
        .iter()
        .filter(|key| stored.producer.contains_key(**key))
        .map(|key| (*key).to_owned())
        .collect();
    if crate::build::scoped::net_bindings::installed_stock::ranked::has_ranks(stored)
        && !stored.producer.contains_key("preference_assessments")
    {
        keys.push("preference_assessments".into());
    }
    if !stored
        .producer
        .contains_key("device_preference_assessments")
        && crate::build::scoped::evaluation_capture::Capture::has_device_preferences(stored)
    {
        keys.push("device_preference_assessments".into());
    }
    if (stored.has_constraint_declarations() || has_ranked_constraint_capture(stored))
        && !stored.producer.contains_key("constraints")
    {
        keys.push("constraints".into());
    }
    if crate::build::scoped::fixed_port_aliases::has_assertions(stored) {
        keys.push(crate::build::scoped::fixed_port_aliases::DISCLOSURE.into());
    }
    if has_constrained_net_bindings(stored)
        && !stored.producer.contains_key("constrained_net_cables")
    {
        keys.push("constrained_net_cables".into());
    }
    if !stored.producer.contains_key("hierarchy_context")
        && stored
            .model
            .present
            .contains(&fabric_model::normalized::Table::GraphHierarchy)
    {
        keys.push("hierarchy_context".into());
    }
    if stored
        .model
        .present
        .contains(&fabric_model::normalized::Table::Cables)
        || !stored.graph.rows("tg_cable_mode").is_empty()
        || !stored.graph.rows("tg_cable_free").is_empty()
    {
        keys.push("link_configurations".to_owned());
    }
    for name in STORED_AS_TERM_FACT {
        if stored
            .graph
            .rows("term_fact")
            .iter()
            .any(|r| r[1] == Val::text(*name))
        {
            keys.push((*name).to_owned());
        }
    }
    for name in [
        crate::model_store::LINK_REQUESTS_FACT,
        crate::build::bandwidth::FACT,
        crate::build::scoped::rack_units::FACT,
        crate::build::scoped::placement_frames::FACT,
    ] {
        if !stored.producer.contains_key(name)
            && stored
                .graph
                .rows("term_fact")
                .iter()
                .any(|row| row[1] == Val::text(name))
        {
            keys.push(name.into());
        }
    }
    if !stored.producer.contains_key("evidence") && evidence_inputs(stored).is_some() {
        keys.push("evidence".into());
    }
    if !stored.producer.contains_key("physical_route_context")
        && stored
            .model
            .root_facts
            .contains_key(crate::build::fixed_routes_terms::STORED_FACT)
    {
        keys.push("physical_route_context".into());
    }
    if stored
        .model
        .root_facts
        .get(crate::build::fixed_routes_terms::STORED_FACT)
        .and_then(|fact| fact["assignments"].as_array())
        .is_some_and(|assignments| !assignments.is_empty())
    {
        keys.push(crate::build::fixed_routes_terms::assignment_classes::DISCLOSURE.into());
    }
    if !stored.producer.contains_key("hop_constraints")
        && stored.graph.rows("term_fact").iter().any(|row| {
            matches!(&row[1], Val::Text(name) if matches!(name.as_str(),
                crate::build::domains::named_capture::FACT
                    | crate::build::domains::cell_capture::FACT
                    | crate::verilog_wiring::HOP_CAPTURE_FACT))
        })
    {
        keys.push("hop_constraints".into());
    }
    keys.sort();
    keys
}

/// Reads a stored producer fact or its on-demand public projection (RT-ARCH-1046).
/// `link_configurations` contains `{mode, rate_bps, length_nm, count}` per cable class.
/// The stock rank and assessment projections preserve the public order and expand only here.
pub fn producer_fact(
    stored: &crate::model_store::StoredModel,
    key: &str,
) -> anyhow::Result<Option<serde_json::Value>> {
    use crate::build::scoped::evaluation_capture::{Capture, FACT};
    use crate::build::scoped::net_bindings::installed_stock::ranked;
    if key == "resolution" && ranked::has_ranks(stored) {
        return crate::model_store::resolution_ranks::public_stock_axis(
            stored.producer[key].clone(),
        )
        .map(Some);
    }
    if key == "preference_assessments" && ranked::has_ranks(stored) {
        let mut combined: Vec<crate::verilog_constraints::PreferenceAssessment> =
            if let Some(existing) = stored.producer.get(key) {
                serde_json::from_value(existing.clone())?
            } else {
                Vec::new()
            };
        combined.extend(ranked::assessments(stored)?);
        crate::build::passive_requirements::sort_assessments(&mut combined);
        return Ok(Some(serde_json::to_value(combined)?));
    }
    if key == crate::build::scoped::fixed_port_aliases::DISCLOSURE {
        return crate::build::scoped::fixed_port_aliases::disclosure(stored);
    }
    if key == "constrained_net_cables"
        && !stored.producer.contains_key(key)
        && has_constrained_net_bindings(stored)
    {
        return crate::build::scoped::net_bindings::cables(stored).map(Some);
    }
    if key == "device_preference_assessments"
        && !stored.producer.contains_key(key)
        && Capture::has_device_preferences(stored)
    {
        use anyhow::Context;
        let fold = crate::verilog_devices::saved_fold(stored)?
            .context("missing scoped device choice declarations")?;
        return Ok(Some(serde_json::to_value(fold.assessments(&stored.model))?));
    }
    if key == FACT {
        return Ok(Capture::read(stored)?.and_then(|_| stored.producer.get(FACT).cloned()));
    }
    if key == "constraints" && !stored.producer.contains_key(key) {
        let ranked = if has_ranked_constraint_capture(stored) {
            match Capture::read(stored)? {
                Some(capture) => capture.effective_ranked_constraints(stored)?,
                None => None,
            }
        } else {
            None
        };
        let constraints = match ranked {
            Some(ranked) => Some(ranked),
            None => stored.constraint_declarations()?,
        };
        return constraints
            .map(serde_json::to_value)
            .transpose()
            .map_err(Into::into);
    }
    if key == "hierarchy_context" && !stored.producer.contains_key(key) {
        return hierarchy_context::disclosure(stored);
    }
    if key == crate::build::scoped::rack_units::FACT {
        return crate::build::scoped::rack_units::disclosure(stored);
    }
    if key == crate::build::scoped::placement_frames::FACT {
        return crate::build::scoped::placement_frames::disclosure(stored);
    }
    if key == crate::build::fixed_routes_terms::assignment_classes::DISCLOSURE {
        let Some(routes) = crate::build::fixed_routes_terms::stored_findings(&stored.model)? else {
            return Ok(None);
        };
        let classes = crate::build::fixed_routes_terms::assignment_classes::disclosure(
            &stored.model,
            &routes,
        )?;
        anyhow::ensure!(
            classes.is_some() || routes.assignments.is_empty(),
            "the older seal retains route assignments without their complete placement coverage"
        );
        return Ok(classes);
    }
    if key == "hop_constraints" && !stored.producer.contains_key(key) {
        let mut terms = Vec::new();
        let mut cells = Vec::new();
        let mut wiring = Vec::new();
        for row in stored.graph.rows("term_fact") {
            let [Val::Int(term), Val::Text(name), Val::Text(text)] = row.as_slice() else {
                continue;
            };
            if name == crate::build::domains::named_capture::FACT {
                let fact: crate::build::domains::named_capture::Capture =
                    serde_json::from_str(text)?;
                terms.push(serde_json::json!({"term": term, "fact": fact}));
            } else if name == crate::build::domains::cell_capture::FACT {
                let fact: crate::build::domains::cell_capture::Capture =
                    serde_json::from_str(text)?;
                cells.push(serde_json::json!({"term": term, "fact": fact}));
            } else if name == crate::verilog_wiring::HOP_CAPTURE_FACT {
                let fact: crate::verilog_wiring::WiringHopCapture = serde_json::from_str(text)?;
                wiring.push(serde_json::json!({"term": term, "fact": fact}));
            }
        }
        let coverage = match (!terms.is_empty(), !cells.is_empty(), !wiring.is_empty()) {
            (false, false, false) => return Ok(None),
            (true, false, false) => "named_domains",
            (false, true, false) => "cell_scopes",
            (false, false, true) => "wiring_rules",
            (true, true, false) => "named_domains_and_cell_scopes",
            (true, false, true) => "named_domains_and_wiring_rules",
            (false, true, true) => "cell_scopes_and_wiring_rules",
            (true, true, true) => "named_domains_cell_scopes_and_wiring_rules",
        };
        let mut report = serde_json::json!({"coverage": coverage});
        for (key, facts) in [
            ("terms", terms),
            ("cell_scopes", cells),
            ("wiring_rules", wiring),
        ] {
            if !facts.is_empty() {
                report[key] = serde_json::Value::Array(facts);
            }
        }
        return Ok(Some(report));
    }
    if key == crate::model_store::LINK_REQUESTS_FACT {
        let requests = placing_link_requests(stored)?;
        if !requests.is_empty() {
            return Ok(Some(serde_json::Value::Array(requests)));
        }
    }
    if key == crate::build::bandwidth::FACT {
        let mut facts = Vec::new();
        for row in stored.graph.rows("term_fact") {
            let [Val::Int(term), Val::Text(name), Val::Text(text)] = row.as_slice() else {
                continue;
            };
            if name == key {
                let term = fabric_model::normalized::TermKey(u32::try_from(*term)?);
                let fact: crate::build::bandwidth::Capture = serde_json::from_str(text)?;
                let count = stored.model.placement_counts.get(&term).ok_or_else(|| {
                    anyhow::anyhow!("bandwidth capture names missing term {}", term.0)
                })?;
                facts.push(
                    serde_json::json!({"term": term.0, "count": count.to_string(), "fact": fact}),
                );
            }
        }
        if !facts.is_empty() {
            return Ok(Some(serde_json::Value::Array(facts)));
        }
    }
    if key == "evidence" && !stored.producer.contains_key(key) {
        return elaboration_evidence(stored);
    }
    if key == "physical_route_context" && !stored.producer.contains_key(key) {
        if let Some(classes) =
            crate::build::fixed_routes_terms::pin_classes::disclosure(&stored.model)?
        {
            return Ok(Some(classes));
        }
        let Some(routes) = crate::build::fixed_routes_terms::stored_findings(&stored.model)? else {
            return Ok(None);
        };
        // A positioned connector can be assigned to a deeper class than the pin's declaring
        // scope. A singleton representative alone therefore cannot prove complete coverage.
        // A term with one placement in the whole model also has no multiply placed ancestor.
        if routes.positions.iter().any(|position| {
            position.placements != 1
                || stored
                    .model
                    .placement_counts
                    .get(&fabric_model::normalized::TermKey(position.term))
                    != Some(&1)
        }) {
            return Ok(None);
        }
        return Ok(Some(serde_json::to_value(routes.pins)?));
    }
    if STORED_AS_PRODUCER_FACT.contains(&key) {
        return Ok(stored.producer.get(key).cloned());
    }
    if STORED_AS_TERM_FACT.contains(&key) {
        let mut facts = Vec::new();
        for row in stored.graph.rows("term_fact") {
            if let (Val::Int(term), Val::Text(name), Val::Text(value)) = (&row[0], &row[1], &row[2])
            {
                if name == key {
                    facts.push(serde_json::json!({
                        "term": term,
                        "fact": serde_json::from_str::<serde_json::Value>(value)?,
                    }));
                }
            }
        }
        return Ok((!facts.is_empty()).then_some(serde_json::Value::Array(facts)));
    }
    match key {
        "link_configurations" => {
            let classes = link_configurations(stored)?;
            Ok(Some(serde_json::Value::Array(
                classes
                    .into_iter()
                    .map(|c| {
                        serde_json::json!({
                            "mode": c.mode,
                            "rate_bps": c.rate_bps,
                            "length_nm": c.length_nm,
                            "count": c.cables.to_string(),
                        })
                    })
                    .collect(),
            )))
        }
        _ => Ok(None),
    }
}

fn placing_link_requests(
    stored: &crate::model_store::StoredModel,
) -> anyhow::Result<Vec<serde_json::Value>> {
    use crate::model_store::LINK_REQUESTS_FACT;
    use anyhow::Context;
    use fabric_model::normalized::TermKey;

    let model = &stored.model;
    let mut facts = BTreeMap::new();
    for row in stored.graph.rows("term_fact") {
        let [Val::Int(term), Val::Text(name), Val::Text(text)] = row.as_slice() else {
            continue;
        };
        if name != LINK_REQUESTS_FACT {
            continue;
        }
        let term = TermKey(u32::try_from(*term)?);
        let placing_term = model
            .terms
            .get(&term)
            .context("missing link-request term")?;
        let base = placing_term.variant_of.unwrap_or(term);
        let report = crate::verilog_link_requests::decode_term_fact(text)?;
        let cells: BTreeMap<_, _> = model
            .cells
            .get(&base)
            .into_iter()
            .flatten()
            .map(|cell| (cell.name.as_str(), cell.specification.as_deref()))
            .collect();
        for realized in &report.realizations {
            anyhow::ensure!(
                cells.get(realized.request.as_str()) == Some(&Some(realized.stock.as_str())),
                "term {} link request {} does not name a cell of stock {}",
                term.0,
                realized.request,
                realized.stock
            );
        }
        let count = model
            .placement_counts
            .get(&term)
            .ok_or_else(|| anyhow::anyhow!("link requests name missing term {}", term.0))?;
        facts.insert(
            term,
            serde_json::json!({"term":term.0, "count":count.to_string(), "fact":report}),
        );
    }
    Ok(facts.into_values().collect())
}

fn evidence_inputs(
    stored: &crate::model_store::StoredModel,
) -> Option<(&serde_json::Value, &serde_json::Value)> {
    if stored.sources.is_empty() {
        return None;
    }
    Some((
        stored.producer.get(crate::model_store::ELABORATION_FACT)?,
        stored.producer.get("resolution")?.get("selected")?,
    ))
}

fn elaboration_evidence(
    stored: &crate::model_store::StoredModel,
) -> anyhow::Result<Option<serde_json::Value>> {
    use crate::model_store::{
        input_paths_need_order, ordered_source_artifacts, ELABORATION_INPUT_ORDER_FACT,
    };
    use anyhow::{ensure, Context};
    use fabric_verilog::{elaborate::Evidence, project::InputDigest};
    use std::path::Path;

    let Some((elaboration, selected)) = evidence_inputs(stored) else {
        return Ok(None);
    };
    let sources = if let Some(order) = stored.producer.get(ELABORATION_INPUT_ORDER_FACT) {
        let paths: Vec<String> =
            serde_json::from_value(order.clone()).context("elaboration input order")?;
        ordered_source_artifacts(&stored.sources, &paths)?
    } else {
        ensure!(
            !input_paths_need_order(&stored.sources),
            "This seal did not retain the original input order for files outside the project. Captured input digests appear under sources."
        );
        // The elaborator sorts canonical absolute PathBufs. For local inputs stripping the
        // common project prefix preserves that component-wise order, unlike a string sort.
        let mut sources = stored.sources.iter().collect::<Vec<_>>();
        sources.sort_by(|left, right| Path::new(&left.path).cmp(Path::new(&right.path)));
        sources
    };
    let field = |name| -> anyhow::Result<String> {
        Ok(elaboration
            .get(name)
            .and_then(serde_json::Value::as_str)
            .with_context(|| format!("elaboration evidence has no {name}"))?
            .to_owned())
    };
    let evidence = Evidence {
        profile: field("profile")?,
        tool_version: field("tool_version")?,
        inputs: sources
            .into_iter()
            .map(|source| InputDigest {
                path: source.path.clone().into(),
                sha256: source.sha256.clone(),
            })
            .collect(),
        parameters: serde_json::from_value(selected.clone())
            .context("selected elaboration parameters")?,
    };
    Ok(Some(serde_json::to_value(evidence)?))
}

/// The availability explanation when a flat producer fact has no projection in a term seal.
pub fn unstored_fact_reason(key: &str) -> Option<&'static str> {
    Some(match key {
        "bandwidth_constraints" =>
            "Term bandwidth checks use scoped sets. The flat scope and pin capture is unavailable in this seal.",
        "binding_anchor" =>
            "The term layout carries source and binding integrity through its own seal and certificate.",
        "component_specifications" | "component_bindings" | "components" =>
            "The term layout holds component bindings by term and addresses instances through its hierarchy.",
        "constrained_net_cables" =>
            "The term graph retains the realized cables. This seal has no flat net-to-cable constraint capture.",
        "constraints" =>
            "This seal has no retained flat constraint projection. Applied clauses also contribute to separate scoped facts and check outcomes.",
        "device_preference_assessments" =>
            "This seal records no device preference assessment.",
        "evidence" =>
            "Captured input digests appear under sources. Full elaboration evidence requires a retained tool identity and selected parameters.",
        "hierarchy_context" =>
            "The term layout represents the hierarchy through terms and relative cells. This seal has no flat hierarchy context projection.",
        "hop_constraints" =>
            "The term layout represents domain membership and hop verdicts structurally. This seal has no flat scope and pin capture.",
        "isolation_constraints" | "isolation_encoding" =>
            "This seal has no projected isolation report or encoding for this key.",
        "latency_bounds" =>
            "This seal has no retained latency assessment report.",
        "link_configurations" =>
            "This seal has no retained cable-mode configurations.",
        "link_requests" =>
            "This seal has no retained realized link requests.",
        "optical_budgets" =>
            "This seal has no retained optical budget report.",
        "physical_route_context" =>
            "A complete absolute route pin map is unavailable. Fixed route facts can retain representative pins for placement classes.",
        "power_budgets" =>
            "This seal has no retained power budget assessment.",
        "preference_assessments" =>
            "This seal has no retained flat route, cable stock, or placement preference report.",
        "resolution" | "resolution_encoding" =>
            "This seal has no projected parameter-resolution report or encoding for this key.",
        "service_bindings" =>
            "This seal has no retained service binding class.",
        _ => return None,
    })
}

#[cfg(test)]
mod packed_tests {
    use super::*;

    fn graph_with_a_closed_run() -> TermGraphs {
        let mut g = TermGraphs::default();
        g.push(
            "tg_closed",
            runs::pack_closed(3, &[(10, 2), (11, 2), (12, 2)])[0].clone(),
        );
        g.push("tg_vertex", vec![Val::Int(3)]);
        g
    }

    #[test]
    #[should_panic(expected = "holds packed runs")]
    fn a_packed_table_is_not_readable_as_rows() {
        let g = graph_with_a_closed_run();
        let _ = g.rows("tg_closed");
    }

    #[test]
    fn a_packed_table_is_read_by_column_name_and_unpacked_by_its_row() {
        let g = graph_with_a_closed_run();
        assert_eq!(g.row_count("tg_closed"), 1);
        let rows = g.packed("tg_closed");
        let row = rows.iter().next().unwrap();
        assert_eq!(row.int("term").unwrap(), 3);
        // One row states three classes: the count of rows is not the count of items.
        assert_eq!(
            row.closed_items().unwrap(),
            vec![(3, 10, 2), (3, 11, 2), (3, 12, 2)]
        );
        // A table of one item per row is read as before.
        assert_eq!(g.rows("tg_vertex").len(), 1);
    }

    #[test]
    #[should_panic(expected = "has no column")]
    fn a_column_the_table_does_not_have_is_refused_by_name() {
        let g = graph_with_a_closed_run();
        let rows = g.packed("tg_closed");
        let _ = rows.iter().next().unwrap().val("strands");
    }

    #[test]
    #[should_panic(expected = "is not a packed table")]
    fn only_packed_tables_open_as_packed() {
        let g = graph_with_a_closed_run();
        let _ = g.packed("tg_vertex");
    }
}
