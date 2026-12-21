//! `computwin route`: the routing harness (RT-ARCH-796). CompuTwin states
//! which links must connect and within what length, a router the user
//! installed produces copper, and CompuTwin checks it. No router is bundled.
use anyhow::{bail, Context, Result};
use clap::Subcommand;
use fabric_engine::{
    build::{context_index::ContextIndex, LocalCell},
    scoped_records::ScopedRecords,
};
use fabric_model::normalized::{RowKey, Table, TermKey, REL};
use fabric_route::{
    check, connectivity::analyze, contract::JOB_FORMAT, parse_dsn, parse_ses, router::sha256_bytes,
    run_harness, FileIdentity, Finding, Freerouting, HarnessOutcome, LengthBudget, LinkObligation,
    LinkStatus, ModelCheck, Nm, RouteJob, RouterSettings,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::Duration,
};

#[derive(Subcommand)]
pub enum RouteAction {
    /// Write a route job: the board nets that must connect, with optional
    /// length budgets
    Job {
        /// Specctra DSN board exported by the EDA tool
        board: PathBuf,
        /// Nets that must connect; default: every net with two or more pins
        #[arg(long = "net")]
        nets: Vec<String>,
        /// Length budget NET=LENGTH with a unit, e.g. CLK=40.01mm
        #[arg(long = "budget")]
        budgets: Vec<String>,
        /// Output job JSON
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Before routing, name pins a track of the board's default width cannot
    /// leave (every straight exit blocked by foreign copper within clearance)
    Lint {
        /// Specctra DSN board; its own wiring (for example a fanout) counts
        board: PathBuf,
        /// Router session (SES) whose copper also counts
        #[arg(long)]
        session: Option<PathBuf>,
        /// Write the blocked pins as JSON
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Check routed copper against a route job, without running a router
    Check {
        /// Route job JSON (`computwin route job`)
        job: PathBuf,
        /// Specctra DSN board; its own wiring is checked unless --session is given
        board: PathBuf,
        /// Router session (SES); checked together with the board's fixed wiring
        #[arg(long)]
        session: Option<PathBuf>,
        /// Built graph directory or sealed model file of the design: the
        /// routed copper is also compared with the board links the design
        /// requires, in the reconcile report form
        #[arg(long)]
        design: Option<PathBuf>,
        /// The design's board (component path) this board is, when the design
        /// designates parts on more than one
        #[arg(long, requires = "design")]
        on_board: Option<String>,
        /// Write the check as JSON
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Run a user-installed router, then check each attempt against the job
    Run {
        /// Route job JSON (`computwin route job`)
        job: PathBuf,
        /// Specctra DSN board given to the router; never modified
        board: PathBuf,
        /// Freerouting jar you installed (or COMPUTWIN_FREEROUTING_JAR);
        /// CompuTwin does not bundle Freerouting
        #[arg(long, env = "COMPUTWIN_FREEROUTING_JAR")]
        freerouting_jar: PathBuf,
        /// Java executable
        #[arg(long, env = "COMPUTWIN_JAVA", default_value = "java")]
        java: PathBuf,
        /// Extra JVM option, e.g. -Xmx4g
        #[arg(long = "java-option", allow_hyphen_values = true)]
        java_options: Vec<String>,
        /// Seconds before an attempt is stopped
        #[arg(long, default_value_t = 600)]
        timeout: u64,
        /// Router setting KEY=VALUE applied to every attempt
        #[arg(long = "setting")]
        settings: Vec<String>,
        /// Autorouter passes per attempt, tried in order until one passes;
        /// default: one attempt with the router's own default
        #[arg(long = "max-passes", value_delimiter = ',')]
        max_passes: Vec<u32>,
        /// Directory for sessions, logs and report.json
        #[arg(short, long)]
        output: PathBuf,
    },
}

pub fn run(action: RouteAction) -> Result<()> {
    match action {
        RouteAction::Job {
            board,
            nets,
            budgets,
            output,
        } => job(board, nets, budgets, output),
        RouteAction::Check {
            job,
            board,
            session,
            design,
            on_board,
            output,
        } => check_routed(job, board, session, output, || {
            design
                .map(|path| chosen_board(&read_design_model(&path)?, on_board))
                .transpose()
        }),
        RouteAction::Lint {
            board,
            session,
            output,
        } => lint(board, session, output),
        RouteAction::Run {
            job,
            board,
            freerouting_jar,
            java,
            java_options,
            timeout,
            settings,
            max_passes,
            output,
        } => run_router(
            job,
            board,
            Freerouting {
                java,
                jar: freerouting_jar,
                java_options,
                timeout: Duration::from_secs(timeout),
            },
            settings,
            max_passes,
            output,
        ),
    }
}

fn read_board(board: &PathBuf) -> Result<(fabric_route::Dsn, String)> {
    // One read: the digest is of the bytes that are parsed.
    let bytes =
        std::fs::read(board).with_context(|| format!("cannot read board {}", board.display()))?;
    let text = std::str::from_utf8(&bytes)
        .with_context(|| format!("cannot read board {}", board.display()))?;
    let dsn = parse_dsn(text).with_context(|| format!("board {}", board.display()))?;
    Ok((dsn, sha256_bytes(&bytes)))
}

fn read_job(path: &PathBuf) -> Result<RouteJob> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read route job {}", path.display()))?;
    let job =
        RouteJob::from_json(&text).with_context(|| format!("route job {}", path.display()))?;
    job.validate_shape()?;
    Ok(job)
}

fn job(board: PathBuf, nets: Vec<String>, budgets: Vec<String>, output: PathBuf) -> Result<()> {
    let (dsn, sha256) = read_board(&board)?;
    let mut budget = BTreeMap::new();
    for entry in &budgets {
        let (net, length) = entry
            .split_once('=')
            .with_context(|| format!("--budget {entry} must be NET=LENGTH, e.g. CLK=40.01mm"))?;
        budget.insert(net.to_owned(), Nm::parse(length)?);
    }
    let nets = if nets.is_empty() {
        dsn.nets
            .iter()
            .filter(|(_, pins)| pins.len() >= 2)
            .map(|(net, _)| net.clone())
            .collect()
    } else {
        nets
    };
    for net in budget.keys() {
        if !nets.contains(net) {
            bail!("--budget names net {net}, which is not a routed link of this job");
        }
    }
    let job = RouteJob {
        format: JOB_FORMAT.into(),
        board: FileIdentity {
            path: board.display().to_string(),
            sha256,
        },
        links: nets
            .iter()
            .map(|net| LinkObligation {
                id: net.clone(),
                nets: vec![net.clone()],
                length_budget: budget.get(net).map(|max| LengthBudget {
                    max: *max,
                    enforcement: Default::default(),
                }),
                matched_group: None,
                pathway_limits: vec![],
            })
            .collect(),
        matched_groups: Vec::new(),
    };
    job.validate_shape()?;
    job.validate_nets(&dsn.nets.keys().cloned().collect())?;
    std::fs::write(&output, serde_json::to_vec_pretty(&job)?)?;
    println!(
        "Route job: {} links ({} with length budgets) on {}",
        job.links.len(),
        budget.len(),
        board.display()
    );
    Ok(())
}

fn print_check(check: &ModelCheck) {
    for link in &check.links {
        if link.status == LinkStatus::Passed {
            continue;
        }
        let reasons = link
            .findings
            .iter()
            .map(|finding| match finding {
                Finding::Open { net, islands } => {
                    format!("{net} is open ({} unconnected islands)", islands.len())
                }
                Finding::OverBudget {
                    net,
                    routed,
                    budget,
                } => format!("{net} is {routed}, over its {budget} budget"),
                Finding::SkewExceeded {
                    group,
                    skew,
                    max_skew,
                    ..
                } => format!("group {group} skew {skew} exceeds {max_skew}"),
                Finding::Unassessed { reason } => format!("unassessed: {reason}"),
            })
            .collect::<Vec<_>>()
            .join("; ");
        println!("  {:?} {}: {reasons}", link.status, link.link);
    }
    println!(
        "Links: {} passed, {} failed, {} unassessed",
        check.summary.passed, check.summary.failed, check.summary.unassessed
    );
    print_rules(&check.rules);
}

fn print_rules(rules: &fabric_route::RuleReport) {
    if let Some((net, width)) = &rules.narrowest_track {
        println!("Narrowest track: {width} ({net})");
    }
    if !rules.narrower_than_rule.is_empty() {
        let segments: usize = rules.narrower_than_rule.iter().map(|n| n.segments).sum();
        println!(
            "Tracks narrower than their rule width: {segments} segments on {} nets",
            rules.narrower_than_rule.len()
        );
        for narrow in rules.narrower_than_rule.iter().take(10) {
            println!(
                "  {}: {} against {} ({} segments)",
                narrow.net, narrow.narrowest, narrow.rule, narrow.segments
            );
        }
    }
    if let Some(closest) = &rules.closest_spacing {
        println!(
            "Closest spacing to another net: {} ({} to {} on {} near {}, {})",
            closest.clearance,
            closest.net,
            closest.other,
            closest.layer,
            closest.near.x,
            closest.near.y
        );
    }
    println!("Clearance violations: {}", rules.clearance_violations.len());
    for violation in rules.clearance_violations.iter().take(10) {
        println!(
            "  {} to {} on {}: {} against {} near {}, {}",
            violation.net,
            violation.other,
            violation.layer,
            violation.clearance,
            violation.rule,
            violation.near.x,
            violation.near.y
        );
    }
    for reason in &rules.unassessed {
        println!("Not assessed: {reason}");
    }
}

/// The design's board links: for each board, the two-ended conductors (board
/// traces) whose ends are terminals of parts that carry a reference
/// designator (`RT_REFERENCE_DESIGNATOR`). A link is `<designator>-<terminal>`
/// at each end, the way a routed netlist names a pin.
struct BoardDesign {
    /// The board's component path.
    board: String,
    /// `(conductor path, end a, end b)`.
    links: Vec<(
        String,
        fabric_route::specctra::PinRef,
        fabric_route::specctra::PinRef,
    )>,
}

/// The board links of the design on `on_board`, or on the one board it has.
fn chosen_board(model: &TermDesign, on_board: Option<String>) -> Result<BoardDesign> {
    model.chosen_board(on_board)
}

/// How many boards a name is needed among, and the first of them in depth-first order
/// (RT-ARCH-1035: never every placement's path).
const NAMED_BOARDS: usize = 8;

fn many_boards(count: u128, first: &[String]) -> String {
    let shown = first.iter().take(NAMED_BOARDS).cloned().collect::<Vec<_>>();
    let more = if count > shown.len() as u128 {
        ", ..."
    } else {
        ""
    };
    format!(
        "the design designates board links on {count} boards (first {}: {}{more}); name one with --on-board",
        shown.len(),
        shown.join(", ")
    )
}

/// The board links one term holds: by the board's path below one placement of the term,
/// `(conductor, end a, end b)` as the flat links read.
type LocalBoards = Vec<(
    String,
    Vec<(
        String,
        fabric_route::specctra::PinRef,
        fabric_route::specctra::PinRef,
    )>,
)>;

/// Sealed placement records used to bind board designators.
pub(crate) struct TermDesign {
    records: ScopedRecords,
    #[cfg(test)]
    local_board_reads: std::cell::Cell<usize>,
}

impl TermDesign {
    fn open(dir: &std::path::Path) -> Result<Self> {
        use crate::term_graph::{MODEL_FILE, SEAL_FILE};
        let seal = fabric_engine::model_store::Seal::from_json(
            &std::fs::read(dir.join(SEAL_FILE)).with_context(|| {
                "route --design input has no model integrity seal (trust/model.sqlite.json)"
            })?,
        )?;
        let model = fabric_engine::model_store::read_normalized(&dir.join(MODEL_FILE), &seal)?;
        let records =
            ScopedRecords::new(fabric_engine::model_store::StoredModel::new(model)?.into())?;
        Ok(Self {
            records,
            #[cfg(test)]
            local_board_reads: std::cell::Cell::new(0),
        })
    }

    /// The reference designator of the part at `part` below the placement of a term at the
    /// absolute path `placement`. The row lives in the term of the nearest physical part that
    /// holds the part (RT-ARCH-1019, `Table::ReferenceDesignators`, keyed by the part's path
    /// below that term), so the path is resolved down the cell chain (variant-aware, a
    /// designator that differs by placement is a variant) and each term on it, deepest first, is
    /// asked for the rest of the path.
    fn designator_at(&self, placement: &str, part: &str) -> Result<Option<String>> {
        let at = join_board_path(placement, part);
        let model = self.records.model();
        for (term, _, key) in self.prefixes(&at).into_iter().rev() {
            let row = RowKey {
                term,
                table: Table::ReferenceDesignators,
                key: key.to_owned(),
            };
            if let Some(designator) = model
                .rows
                .get(&row)
                .and_then(|value| value.get("designator"))
                .and_then(|value| value.as_str())
            {
                return Ok(Some(designator.to_owned()));
            }
        }
        Ok(None)
    }

    /// The term, placement prefix and remaining path at each enclosing instance.
    fn prefixes<'a>(&self, path: &'a str) -> Vec<(TermKey, &'a str, &'a str)> {
        let mut prefixes = vec![(self.records.model().root, "", path)];
        let mut end = 0;
        for cell in self.records.chain_of(path).0 {
            end += usize::from(end != 0) + cell.local.len();
            let (prefix, rest) = path.split_at(end);
            prefixes.push((cell.term, prefix, rest.strip_prefix('/').unwrap_or(rest)));
        }
        prefixes
    }

    /// The topology instance rows of `term` (the owner path relative to the term).
    fn topology_rows(&self, term: TermKey) -> impl Iterator<Item = &serde_json::Value> + '_ {
        let start = RowKey {
            term,
            table: Table::TopoInstances,
            key: String::new(),
        };
        self.records
            .model()
            .rows
            .range(start..)
            .take_while(move |(k, _)| k.term == term && k.table == Table::TopoInstances)
            .map(|(_, row)| row)
    }

    /// The board links of the placement of `term` at the absolute path `placement`, read once:
    /// its `TopoInstances` rows (the owner path relative to the term), the conductors a board
    /// carries whose two ends are designated parts of it.
    fn local_boards(
        &self,
        term: TermKey,
        placement: &str,
        on_board: Option<&str>,
    ) -> Result<LocalBoards> {
        #[cfg(test)]
        self.local_board_reads.set(self.local_board_reads.get() + 1);
        let mut boards = LocalBoards::new();
        let below = |path: &str| -> String {
            let path = path.strip_prefix(REL).unwrap_or(path);
            path.strip_prefix('/').unwrap_or(path).to_owned()
        };
        for row in self.topology_rows(term) {
            let instance: fabric_model::internal_topology::InternalTopologyInstance =
                serde_json::from_value(row.clone())
                    .context("a topology instance row of the model")?;
            for conductor in instance.conductor_ends() {
                let Some(board) = conductor.parent.as_deref().map(below) else {
                    continue;
                };
                if on_board.is_some_and(|name| name != board) {
                    continue;
                }
                let under = format!("{board}/");
                let [(part_a, pin_a), (part_b, pin_b)] = &conductor.ends;
                let designated = |part: &str| -> Result<Option<String>> {
                    let part = below(part);
                    if !board.is_empty() && !part.starts_with(&under) {
                        return Ok(None);
                    }
                    self.designator_at(placement, &part)
                };
                if let (Some(a), Some(b)) = (designated(part_a)?, designated(part_b)?) {
                    let link = (
                        below(&conductor.conductor),
                        fabric_route::specctra::PinRef {
                            component: a,
                            pin: pin_a.clone(),
                        },
                        fabric_route::specctra::PinRef {
                            component: b,
                            pin: pin_b.clone(),
                        },
                    );
                    match boards.iter_mut().find(|(name, _)| *name == board) {
                        Some((_, links)) => links.push(link),
                        None => boards.push((board, vec![link])),
                    }
                }
            }
        }
        Ok(boards)
    }

    /// The board at the absolute `path`: every term on the cell chain above it holds the rows of
    /// the topologies it owns, so each instance prefix reads its own term's board whose path is
    /// the rest of `path`. Cost: the cell chain, never a placement.
    fn board_at(&self, path: &str) -> Result<Option<BoardDesign>> {
        let mut links = Vec::new();
        for (term, prefix, rest) in self.prefixes(path) {
            for (_, found) in self.local_boards(term, prefix, Some(rest))? {
                links.extend(
                    found
                        .into_iter()
                        .map(|(conductor, a, b)| (join_board_path(prefix, &conductor), a, b)),
                );
            }
        }
        Ok((!links.is_empty()).then(|| BoardDesign {
            board: path.to_owned(),
            links,
        }))
    }

    #[cfg(test)]
    pub(crate) fn count_inventory_reads(dir: &std::path::Path) -> Result<(u128, usize)> {
        let design = Self::open(dir)?;
        let inventory = design.inventory()?;
        Ok((inventory.count, design.local_board_reads.get()))
    }

    /// Count the boards and retain the first few paths by composing term contexts.
    fn inventory(&self) -> Result<BoardInventory> {
        let model = self.records.model();
        if !model
            .rows
            .keys()
            .any(|row| row.table == Table::ReferenceDesignators)
        {
            return Ok(BoardInventory::default());
        }
        InventoryWalk {
            design: self,
            contexts: ContextIndex::new(model),
            memo: BTreeMap::new(),
        }
        .summarize(model.root, 0, "", BoardInheritance::default())
    }

    fn chosen_board(&self, on_board: Option<String>) -> Result<BoardDesign> {
        if let Some(name) = on_board {
            return self
                .board_at(&name)?
                .with_context(|| format!("the design designates no board links on {name}"));
        }
        let inventory = self.inventory()?;
        match inventory.count {
            0 => bail!(
                "the design has no board conductor between parts with an RT_REFERENCE_DESIGNATOR"
            ),
            1 => self
                .board_at(&inventory.first[0])?
                .context("the one board of the design has no links"),
            count => bail!("{}", many_boards(count, &inventory.first)),
        }
    }
}

/// Ancestor rows can name parts or boards below this term. Keep only suffixes inside the term:
/// placements with the same context and these same inherited rows have the same inventory.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct BoardInheritance {
    designators: BTreeSet<String>,
    boards: BTreeSet<String>,
}

impl BoardInheritance {
    fn below(&self, cell: &str) -> Self {
        let prefix = format!("{cell}/");
        let suffixes = |paths: &BTreeSet<String>| {
            paths
                .range(cell.to_owned()..)
                .take_while(|path| path.starts_with(cell))
                .filter_map(|path| {
                    if path == cell {
                        Some(String::new())
                    } else {
                        path.strip_prefix(&prefix).map(str::to_owned)
                    }
                })
                .collect()
        };
        Self {
            designators: suffixes(&self.designators),
            boards: suffixes(&self.boards),
        }
    }
}

#[derive(Clone, Default)]
struct BoardInventory {
    count: u128,
    first: Vec<String>,
}

impl BoardInventory {
    fn include_example(&mut self, path: String) {
        let index = self
            .first
            .partition_point(|known| fabric_model::path_order::compare_paths(known, &path).is_lt());
        if index < NAMED_BOARDS {
            if self.first.len() == NAMED_BOARDS {
                self.first.pop();
            }
            self.first.insert(index, path);
        }
    }
}

struct InventoryWalk<'a> {
    design: &'a TermDesign,
    contexts: ContextIndex,
    memo: BTreeMap<(TermKey, u32, BoardInheritance), BoardInventory>,
}

impl InventoryWalk<'_> {
    fn summarize(
        &mut self,
        term: TermKey,
        context: u32,
        placement: &str,
        inheritance: BoardInheritance,
    ) -> Result<BoardInventory> {
        let key = (term, context, inheritance);
        if let Some(inventory) = self.memo.get(&key) {
            return Ok(inventory.clone());
        }

        let effective = self.contexts.rows_term(term, context);
        let mut below = key.2.clone();
        let mut inventory = BoardInventory::default();
        for (board, _) in self.design.local_boards(effective, placement, None)? {
            // Extra conductor rows of the same board contribute to named lookup only.
            if below.boards.insert(board.clone()) {
                inventory.count += 1;
                inventory.include_example(board);
            }
        }
        let start = RowKey {
            term: effective,
            table: Table::ReferenceDesignators,
            key: String::new(),
        };
        let model = self.design.records.model();
        for (row, value) in model.rows.range(start..).take_while(|(key, _)| {
            key.term == effective && key.table == Table::ReferenceDesignators
        }) {
            if value["designator"].is_string() {
                below.designators.insert(row.key.clone());
            }
        }

        for (index, cell) in model.cells_of(term).iter().enumerate() {
            let child_context =
                self.contexts
                    .child_context(term, context, LocalCell(index as u32), cell.child);
            let child = self.summarize(
                cell.child,
                child_context,
                &join_board_path(placement, &cell.name),
                below.below(&cell.name),
            )?;
            inventory.count = inventory
                .count
                .checked_add(child.count)
                .context("too many boards")?;
            for example in child.first {
                inventory.include_example(join_board_path(&cell.name, &example));
            }
        }
        self.memo.insert(key, inventory.clone());
        Ok(inventory)
    }
}

fn join_board_path(prefix: &str, local: &str) -> String {
    match (prefix.is_empty(), local.is_empty()) {
        (true, _) => local.to_owned(),
        (_, true) => prefix.to_owned(),
        _ => format!("{prefix}/{local}"),
    }
}

pub(crate) fn read_design_model(path: &std::path::Path) -> Result<TermDesign> {
    if !path.is_dir()
        && path
            .file_name()
            .is_some_and(|n| n == crate::term_graph::MODEL_FILE)
    {
        let dir = path.parent().unwrap_or(std::path::Path::new("."));
        return TermDesign::open(dir);
    }
    if crate::term_graph::is_sealed_term_model(path) {
        // The stored term model alone: no flat view, at any size (RT-ARCH-1035).
        return TermDesign::open(path);
    }
    bail!(
        "--design takes a built graph directory or a sealed model.sqlite, got {}",
        path.display()
    )
}

/// The routed board against the design, in the designed-versus-observed
/// comparison used for every other as-built source (RT-ARCH-799 slice 12).
///
/// Designed links come from the built model, never from the board's own
/// netlist: each board conductor between terminals of designated parts. The
/// observed links come from the routed copper alone ([`copper_pin_islands`]):
/// a designed link is observed when its two pins are in one copper island,
/// and copper that joins pins the design does not connect is an observed link
/// the design lacks. Only pins of designated parts are compared. A missing
/// link also names the board net the netlist gives either pin, when it gives
/// one; the netlist decides nothing else.
fn board_reconcile_plan(
    design: &BoardDesign,
    dsn: &fabric_route::Dsn,
    copper: &fabric_route::RoutedCopper,
    source: &std::path::Path,
) -> Result<fabric_reconcile::ReconcilePlan> {
    use fabric_model::{CableMedium, ConnectionDef, FabricDef};
    use fabric_reconcile::{
        Diff, Evidence, Lens, ObservedLink, ObservedTopology, ReconcileOptions,
    };

    let designated: std::collections::BTreeSet<&str> = design
        .links
        .iter()
        .flat_map(|(_, a, b)| [a.component.as_str(), b.component.as_str()])
        .collect();
    let mut desired = FabricDef::new(design.board.clone());
    for (conductor, a, b) in &design.links {
        desired.add_connection(ConnectionDef {
            src_path: a.to_string(),
            dst_path: b.to_string(),
            positions: 1,
            length_nm: None,
            length_unknown: Some("board trace length is checked by route check".into()),
            cable_name: Some(conductor.clone()),
            bundle_name: None,
            medium: CableMedium::Copper,
            mate_key: None,
            polarity: None,
            segment_cable_ids: Vec::new(),
        });
    }

    // Pins the copper joins, among designated parts.
    let islands: Vec<Vec<fabric_route::specctra::PinRef>> =
        fabric_route::copper_pin_islands(dsn, copper)?
            .into_iter()
            .map(|island| {
                island
                    .into_iter()
                    .filter(|pin| designated.contains(pin.component.as_str()))
                    .collect()
            })
            .collect();
    let island_of: BTreeMap<&fabric_route::specctra::PinRef, usize> = islands
        .iter()
        .enumerate()
        .flat_map(|(i, island)| island.iter().map(move |pin| (pin, i)))
        .collect();

    // The design's own nets: pins its links join.
    let mut component: BTreeMap<&fabric_route::specctra::PinRef, &fabric_route::specctra::PinRef> =
        BTreeMap::new();
    for (_, a, b) in &design.links {
        let (ra, rb) = (root(&component, a), root(&component, b));
        if ra != rb {
            component.insert(ra, rb);
        }
    }
    fn root<'a>(
        parent: &BTreeMap<&'a fabric_route::specctra::PinRef, &'a fabric_route::specctra::PinRef>,
        mut pin: &'a fabric_route::specctra::PinRef,
    ) -> &'a fabric_route::specctra::PinRef {
        while let Some(next) = parent.get(pin) {
            pin = next;
        }
        pin
    }

    let evidence = Evidence::import_now(format!("route check {}", source.display()));
    let link =
        |a: &fabric_route::specctra::PinRef, b: &fabric_route::specctra::PinRef| ObservedLink {
            src_device: a.component.clone(),
            src_port: a.to_string(),
            dst_device: b.component.clone(),
            dst_port: b.to_string(),
            cable_id: None,
            connector_type: None,
            medium: Some(CableMedium::Copper),
            length_m: None,
            evidence: evidence.clone(),
        };
    let mut observed = ObservedTopology::empty_now(source.display().to_string());
    for (_, a, b) in &design.links {
        if matches!((island_of.get(a), island_of.get(b)), (Some(x), Some(y)) if x == y) {
            observed.links.push(link(a, b));
        }
    }
    // Copper joining pins the design does not connect: one link between the
    // first pins of each design net the island touches.
    for island in &islands {
        let mut firsts: BTreeMap<&fabric_route::specctra::PinRef, &fabric_route::specctra::PinRef> =
            BTreeMap::new();
        for pin in island {
            firsts.entry(root(&component, pin)).or_insert(pin);
        }
        let mut firsts = firsts.into_values();
        if let Some(first) = firsts.next() {
            for other in firsts {
                observed.links.push(link(first, other));
            }
        }
    }

    let mut plan = fabric_reconcile::reconcile(
        &desired,
        &observed,
        &ReconcileOptions {
            // The design is the truth for a board: a link it requires that
            // the copper does not make is missing, not "not yet built".
            lens: Lens::DesiredOnly,
            ..Default::default()
        },
    );
    let net_of = |pin: &str| {
        dsn.nets.iter().find_map(|(net, pins)| {
            pins.iter()
                .any(|p| p.to_string() == pin)
                .then_some(net.as_str())
        })
    };
    for diff in &mut plan.diffs {
        if let Diff::Missing {
            description,
            desired_src,
            desired_dst,
            ..
        } = diff
        {
            if let Some(net) = net_of(desired_src).or_else(|| net_of(desired_dst)) {
                description.push_str(&format!(" (board net {net})"));
            }
        }
    }
    Ok(plan)
}

fn check_routed(
    job: PathBuf,
    board: PathBuf,
    session: Option<PathBuf>,
    output: Option<PathBuf>,
    design: impl FnOnce() -> Result<Option<BoardDesign>>,
) -> Result<()> {
    let job = read_job(&job)?;
    let (dsn, sha256) = read_board(&board)?;
    let copper = match &session {
        // The router keeps the board's fixed and protected copper but leaves
        // it out of its session, as `computwin route run` does.
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("cannot read session {}", path.display()))?;
            dsn.wiring
                .kept_by_router()
                .merged(&parse_ses(&text).with_context(|| format!("session {}", path.display()))?)
        }
        None => dsn.wiring.clone(),
    };
    let result = analyze(&dsn, &copper, &sha256)?;
    let checked = check(&job, &result);
    let mut differences = 0;
    if let Some(chosen) = design()? {
        let plan = board_reconcile_plan(&chosen, &dsn, &copper, &board)?;
        differences = plan.diffs.len();
        println!("{plan}");
    }
    print_check(&checked);
    if let Some(output) = output {
        std::fs::write(output, serde_json::to_vec_pretty(&checked)?)?;
    }
    if checked.summary.failed + checked.summary.unassessed > 0 {
        bail!(
            "{} of {} links did not pass",
            checked.summary.failed + checked.summary.unassessed,
            checked.links.len()
        );
    }
    if differences > 0 {
        bail!("the routed copper differs from the design: {differences} difference(s)");
    }
    Ok(())
}

fn run_router(
    job: PathBuf,
    board: PathBuf,
    router: Freerouting,
    settings: Vec<String>,
    max_passes: Vec<u32>,
    output: PathBuf,
) -> Result<()> {
    let job = read_job(&job)?;
    let mut base = RouterSettings::default();
    for entry in &settings {
        let (key, value) = entry
            .split_once('=')
            .with_context(|| format!("--setting {entry} must be KEY=VALUE"))?;
        base.0.insert(key.to_owned(), value.to_owned());
    }
    let attempts = if max_passes.is_empty() {
        vec![base]
    } else {
        max_passes
            .iter()
            .map(|passes| {
                let mut attempt = base.clone();
                attempt
                    .0
                    .insert("router.autorouter.max_passes".into(), passes.to_string());
                attempt
            })
            .collect()
    };
    std::fs::create_dir_all(&output)?;
    let report = run_harness(&router, &job, &board, &output, &attempts)?;
    std::fs::write(
        output.join("report.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    for attempt in &report.attempts {
        let p = &attempt.provenance;
        println!(
            "Attempt {}: {} {} exit={:?}{} in {} s",
            attempt.index,
            p.router,
            p.router_version.as_deref().unwrap_or("(version unknown)"),
            p.exit_code,
            if p.timed_out { " timed out" } else { "" },
            p.finished_unix_ms.saturating_sub(p.started_unix_ms) / 1000
        );
        if let Some(error) = &attempt.error {
            println!("  no checkable result: {error}");
        }
        if let Some(check) = &attempt.check {
            print_check(check);
        }
    }
    println!("Report: {}", output.join("report.json").display());
    match report.outcome {
        HarnessOutcome::Passed { attempt } => {
            println!("Routed: every link passed on attempt {attempt}");
            Ok(())
        }
        HarnessOutcome::NotPassed { reason, links } => {
            bail!("{reason}; {} links not passing", links.len())
        }
    }
}

fn lint(board: PathBuf, session: Option<PathBuf>, output: Option<PathBuf>) -> Result<()> {
    let text = std::fs::read_to_string(&board)
        .with_context(|| format!("cannot read board {}", board.display()))?;
    let dsn =
        fabric_route::parse_dsn(&text).with_context(|| format!("board {}", board.display()))?;
    let copper = match &session {
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("cannot read session {}", path.display()))?;
            dsn.wiring.kept_by_router().merged(
                &fabric_route::parse_ses(&text)
                    .with_context(|| format!("session {}", path.display()))?,
            )
        }
        None => dsn.wiring.clone(),
    };
    let blocked = fabric_route::blocked_pins(&dsn, &copper)?;
    let width = dsn
        .default_width
        .map(fabric_route::Nm)
        .unwrap_or(fabric_route::Nm(0));
    let clearance = dsn
        .clearance
        .map(fabric_route::Nm)
        .unwrap_or(fabric_route::Nm(0));
    for pin in &blocked {
        println!(
            "  Blocked {} ({}): no exit for a {width} track at {clearance} clearance, and no room for a via; boxed in by {}",
            pin.pin,
            pin.net,
            pin.blockers.join(", ")
        );
    }
    println!("Pins with no exit: {}", blocked.len());
    if let Some(output) = output {
        std::fs::write(output, serde_json::to_vec_pretty(&blocked)?)?;
    }
    if !blocked.is_empty() {
        bail!(
            "{} pins have no legal exit; fix them before routing",
            blocked.len()
        );
    }
    Ok(())
}
