//! Net normalization per module type (RT-ARCH-814 slice 1a, bundles in 4b.3d).
//!
//! The flat union-find the engine used to build joins every port bit of every instance, keyed by
//! cloned hierarchy paths. A net is determined by the module bodies alone, so it is computed once per
//! derived module type here, over ranges, never per bit:
//!
//! 1. **Local classes.** Each type has a scope of wires (the numbers of its own port wires and of the
//!    parent-side bits its cells connect), held as sorted disjoint [`Atom`]s. A class is a *bundle*:
//!    equal-length atoms joined position-wise, standing for `width` different nets; a net is
//!    `(class, offset)`.
//! 2. **Composition.** A parent does not inherit a child's internal cuts. A child exports only its
//!    port-to-port shorts ([`TypeNets::shorts`]: ranges of its own ports that its body joins to each
//!    other); for each cell the parent joins the parent-side ranges of two shorted child port ranges.
//!    Everything else about a child pin is looked up in the child on demand, through the cell's
//!    attachments ([`CellNets::attach`]). The global net of a wire is then (placement, class, offset),
//!    resolved by walking placements upward while the net is attached to a pin of the parent
//!    ([`NetClasses::global_net`]).
//! 3. **Expansion.** [`NetClasses::expand`] gives today's per-bit structure ([`per_bit`]): the engine
//!    replays each cell's bind program ([`per_bit::CellNets::steps`]) in the flat instance order to
//!    reproduce the global node numbering and representatives exactly. [`NetClasses::build_per_bit`] is
//!    the old per-bit builder, kept as the law-test oracle: the expansion equals it.
//!
//! The counts ([`NetClasses::summary`]) need no expansion.
use crate::ranges::{Atom, RangeDsu};
use anyhow::{bail, Context, Result};
use fabric_design::ir::{Bits, Module, Run};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What stops the bind program of a cell, in the order the flat walk meets it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepError {
    /// The cell connects a port with a different number of bits (the port name).
    WrongWidth(String),
    /// A constant on the child side of a port bit.
    ConstantChild,
    /// A constant on the parent side of a port bit.
    ConstantParent,
}

/// A range of a child's port attached to a range of the parent's wires, and the bundle the parent
/// range lies in. Ports are numbered in name order. The range is split at the atoms of the parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attach {
    pub port: u32,
    pub port_offset: u64,
    pub len: u64,
    /// The class of the parent that holds the attached wires, and where in it they start.
    pub class: u32,
    pub class_offset: u64,
    /// The first parent wire (the wire number the parent connection names there).
    pub wire: u64,
}

/// How one cell attaches to its parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellNets {
    pub name: String,
    pub module_type: String,
    /// Per connected port range, ports in name order and offsets ascending: the join sequence of
    /// the flat walk, as ranges. Only what the walk reaches before an error.
    pub attach: Vec<Attach>,
    /// Set when the program stops early; the flat walk fails at this cell. Found without visiting
    /// each bit.
    pub error: Option<StepError>,
    /// Touched nets of the child (a count) that are not attached here: each is a net born in a
    /// placement.
    pub new_nets: u64,
}

impl CellNets {
    /// The parent net a child port position is attached to, if the program reached it.
    pub fn parent_of(&self, port: u32, position: u64) -> Option<(u32, u64)> {
        let at = self
            .attach
            .partition_point(|a| (a.port, a.port_offset) <= (port, position));
        let a = self.attach.get(at.checked_sub(1)?)?;
        (a.port == port && position < a.port_offset + a.len)
            .then(|| (a.class, a.class_offset + (position - a.port_offset)))
    }

    /// The parent net a net of the child is attached to (through any pin of its class that the
    /// program reached), by looking the child's pins up in the child.
    pub fn parent_net(&self, child: &TypeNets, class: u32, offset: u64) -> Option<(u32, u64)> {
        for &atom in child.atoms_of(class) {
            for piece in child.pieces_of_atom(atom as usize) {
                if let Some(net) = self.parent_of(piece.port, piece.offset + offset) {
                    return Some(net);
                }
            }
        }
        None
    }
}

/// The offsets of a class that a child pin attached to the type touches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Touched {
    None,
    All,
    /// Sorted disjoint `[lo, hi)` ranges, not all of the class.
    Ranges(Vec<(u64, u64)>),
}

impl Touched {
    fn from_ranges(ranges: Vec<(u64, u64)>, width: u64) -> Self {
        match ranges.as_slice() {
            [] => Touched::None,
            [(0, hi)] if *hi == width => Touched::All,
            _ => Touched::Ranges(ranges),
        }
    }
    pub fn count(&self, width: u64) -> u64 {
        match self {
            Touched::None => 0,
            Touched::All => width,
            Touched::Ranges(r) => r.iter().map(|(lo, hi)| hi - lo).sum(),
        }
    }
    pub fn contains(&self, offset: u64) -> bool {
        match self {
            Touched::None => false,
            Touched::All => true,
            Touched::Ranges(r) => {
                let at = r.partition_point(|(lo, _)| *lo <= offset);
                at > 0 && offset < r[at - 1].1
            }
        }
    }
    /// How many offsets of the sorted disjoint `ranges` are touched.
    fn overlap(&self, ranges: &[(u64, u64)]) -> u64 {
        match self {
            Touched::None => 0,
            Touched::All => ranges.iter().map(|(lo, hi)| hi - lo).sum(),
            Touched::Ranges(other) => {
                let (mut i, mut j, mut total) = (0, 0, 0);
                while i < ranges.len() && j < other.len() {
                    let (lo, hi) = (ranges[i].0.max(other[j].0), ranges[i].1.min(other[j].1));
                    if lo < hi {
                        total += hi - lo;
                    }
                    if ranges[i].1 < other[j].1 {
                        i += 1;
                    } else {
                        j += 1;
                    }
                }
                total
            }
        }
    }
}

/// Two ranges of the type's own ports that its body joins to each other (a feed-through): port `a`
/// at `offset_a` and port `b` at `offset_b` are the same nets for `len` positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortShort {
    pub port_a: u32,
    pub offset_a: u64,
    pub port_b: u32,
    pub offset_b: u64,
    pub len: u64,
}

/// A range of one of the type's own ports that lies in one atom: port `port` from `offset` for the
/// atom's length. Atoms are cut at the ends of every port run, so each port run is a whole number
/// of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortPiece {
    pub port: u32,
    pub offset: u64,
    pub atom: u32,
}

/// The local net structure of one module type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeNets {
    /// The scope's wires as sorted disjoint ranges: own port wires and the parent-side wires of its
    /// cells. Each atom lies in one class and is as long as the class is wide.
    pub atoms: Vec<Atom>,
    /// Bundles.
    pub classes: u32,
    /// Per class: the number of nets it stands for.
    pub widths: Vec<u64>,
    /// Per class: the offsets a child pin of this body is attached to (the flat walk touches those
    /// nets from inside this body).
    pub touched: Vec<Touched>,
    pub cells: Vec<CellNets>,
    /// Exported upward: the port-to-port shorts, each class's first port range against the others.
    pub shorts: Vec<PortShort>,
    /// Port ranges by atom, sorted by (port, offset).
    pieces: Vec<PortPiece>,
    /// `pieces` indices by atom: `by_atom[by_atom_start[a]..by_atom_start[a + 1]]`.
    by_atom_start: Vec<u32>,
    by_atom: Vec<u32>,
    /// Atom indices by class.
    class_start: Vec<u32>,
    class_atoms: Vec<u32>,
    /// Total touched nets.
    touched_total: u64,
}

impl TypeNets {
    /// The class of a wire and its offset in the class, if the wire is in the scope.
    pub fn class_of_wire(&self, wire: u64) -> Option<(u32, u64)> {
        let at = self.atoms.partition_point(|a| a.first <= wire);
        let atom = self.atoms.get(at.checked_sub(1)?)?;
        (wire < atom.first + atom.len).then(|| (atom.class, wire - atom.first))
    }
    /// The nets of the type: the sum of the widths (what per-bit classes would number).
    pub fn bits(&self) -> u64 {
        self.widths.iter().sum()
    }
    pub fn touched_bits(&self) -> u64 {
        self.touched_total
    }
    pub fn touched_classes(&self) -> u64 {
        self.touched_total
    }
    /// Atom indices of a class, ascending.
    pub fn atoms_of(&self, class: u32) -> &[u32] {
        let c = class as usize;
        &self.class_atoms[self.class_start[c] as usize..self.class_start[c + 1] as usize]
    }
    /// The port ranges of one atom (each covers the whole atom).
    pub fn pieces_of_atom(&self, atom: usize) -> impl Iterator<Item = &PortPiece> {
        self.by_atom[self.by_atom_start[atom] as usize..self.by_atom_start[atom + 1] as usize]
            .iter()
            .map(|i| &self.pieces[*i as usize])
    }
    /// The wire at a port position, if the port holds a wire there.
    pub fn port_wire(&self, port: u32, position: u64) -> Option<u64> {
        let at = self
            .pieces
            .partition_point(|p| (p.port, p.offset) <= (port, position));
        let piece = self.pieces.get(at.checked_sub(1)?)?;
        let atom = &self.atoms[piece.atom as usize];
        (piece.port == port && position < piece.offset + atom.len)
            .then(|| atom.first + (position - piece.offset))
    }
    /// A port range as nets: `(position, len, class, class_offset)` segments in position order,
    /// leaving out positions that hold a constant.
    pub fn port_range(&self, port: u32, offset: u64, len: u64) -> Vec<(u64, u64, u32, u64)> {
        let mut out = Vec::new();
        let mut at = self
            .pieces
            .partition_point(|p| (p.port, p.offset) <= (port, offset))
            .saturating_sub(1);
        while let Some(piece) = self.pieces.get(at) {
            if piece.port > port || piece.offset >= offset + len {
                break;
            }
            let atom = &self.atoms[piece.atom as usize];
            let (lo, hi) = (
                piece.offset.max(offset),
                (piece.offset + atom.len).min(offset + len),
            );
            if piece.port == port && lo < hi {
                out.push((lo, hi - lo, atom.class, lo - piece.offset));
            }
            at += 1;
        }
        out
    }
    /// The ranges of the whole type: wires plus attachments, counting runs (the work of unioning
    /// the type once as ranges).
    pub fn work(&self) -> usize {
        self.atoms.len() + self.attachments()
    }
    pub fn attachments(&self) -> usize {
        self.cells.iter().map(|c| c.attach.len()).sum()
    }
    /// Per-bit wires plus per-bit joins: the work the per-bit structure would take.
    pub fn bit_work(&self) -> u64 {
        let wires: u64 = self.atoms.iter().map(|a| a.len).sum();
        let joins: u64 = self
            .cells
            .iter()
            .flat_map(|c| c.attach.iter())
            .map(|a| a.len)
            .sum();
        wires + joins
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetClasses {
    pub top: String,
    pub types: BTreeMap<String, TypeNets>,
}

/// Numbers available without expanding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetSummary {
    pub module_types: usize,
    /// Nets of the types over all types: the number of per-bit local classes.
    pub net_classes: u64,
    /// Bundles over all types.
    pub bundles: u64,
    /// Atoms plus attachments over all types: the unique net work as ranges.
    pub unique_net_work: usize,
    /// Wires plus joins over all types: the unique net work per bit.
    pub bit_work: u64,
    /// Nets of the flat design: connected components of the nodes the flat walk touches.
    pub flat_nets: u128,
}

/// A net named by where it is born and which class and offset it is there.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GlobalNet {
    /// Cell indices from the top to the placement the net is born in (empty: the top).
    pub placement: Vec<usize>,
    pub class: NetClass,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NetClass {
    /// The class and the offset in it.
    Class(u32, u64),
    /// A wire of the scope that nothing connects: its own net.
    Isolated(u64),
}

fn merge_ranges(mut ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    ranges.sort_unstable();
    let mut out: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
    for (lo, hi) in ranges {
        match out.last_mut() {
            Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    out
}

/// The wire runs `(first, len)` of a connection over positions `[offset, offset + len)`; the
/// starts are the cumulative run starts of the connection.
fn wire_runs(bits: &Bits, starts: &[u64], offset: u64, len: u64) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    let mut at = starts.partition_point(|s| *s <= offset).saturating_sub(1);
    let end = offset + len;
    while at < bits.runs().len() && starts[at] < end {
        let run = &bits.runs()[at];
        let (lo, hi) = (
            starts[at].max(offset),
            (starts[at] + run.len() as u64).min(end),
        );
        if let Run::Wires { first, .. } = run {
            if lo < hi {
                out.push((first + (lo - starts[at]), hi - lo));
            }
        }
        at += 1;
    }
    out
}

fn run_starts(bits: &Bits) -> Vec<u64> {
    let mut at = 0;
    bits.runs()
        .iter()
        .map(|run| {
            let start = at;
            at += run.len() as u64;
            start
        })
        .collect()
}

/// What the program of one cell reached: the attached ranges, where it stopped and why.
struct Program {
    /// `(port, port_offset, len, parent wire)`.
    pieces: Vec<(u32, u64, u64, u64)>,
    error: Option<StepError>,
    /// Per child port: how many positions from its start the program joined.
    reached: Vec<u64>,
}

/// The bind program of a cell as ranges, in the order the flat walk meets it.
fn program(cell: &fabric_design::ir::Cell, child: &Module) -> Program {
    let mut out = Program {
        pieces: Vec::new(),
        error: None,
        reached: vec![0; child.ports.len()],
    };
    'ports: for (index, (port_name, port)) in child.ports.iter().enumerate() {
        let Some(parent_bits) = cell
            .connections
            .get(port_name)
            .filter(|bits| !bits.is_empty())
        else {
            continue;
        };
        if parent_bits.len() != port.bits.len() {
            out.error = Some(StepError::WrongWidth(port_name.clone()));
            break;
        }
        // The pieces are split at the runs of the parent only: a piece is a range of child port
        // positions, whatever the wire numbers behind them. The first constant of the child port
        // is found on its own.
        let mut child_constant = u64::MAX;
        let mut at = 0u64;
        for run in port.bits.runs() {
            if matches!(run, Run::Constant { .. }) {
                child_constant = at;
                break;
            }
            at += run.len() as u64;
        }
        let mut position = 0u64;
        for run in parent_bits.runs() {
            let len = run.len() as u64;
            match run {
                Run::Constant { .. } => {
                    out.error = Some(if child_constant <= position {
                        StepError::ConstantChild
                    } else {
                        StepError::ConstantParent
                    });
                    out.reached[index] = position;
                    break 'ports;
                }
                Run::Wires { first, .. } => {
                    if child_constant < position + len {
                        if child_constant > position {
                            out.pieces.push((
                                index as u32,
                                position,
                                child_constant - position,
                                *first,
                            ));
                        }
                        out.error = Some(StepError::ConstantChild);
                        out.reached[index] = child_constant;
                        break 'ports;
                    }
                    out.pieces.push((index as u32, position, len, *first));
                    position += len;
                }
            }
        }
        out.reached[index] = position;
    }
    out
}

impl NetClasses {
    pub fn build(top: &str, modules: &BTreeMap<String, Module>) -> Result<Self> {
        let mut out = Self {
            top: top.to_owned(),
            types: BTreeMap::new(),
        };
        let mut active = BTreeSet::new();
        out.visit(top, modules, &mut active)?;
        Ok(out)
    }

    fn visit(
        &mut self,
        name: &str,
        modules: &BTreeMap<String, Module>,
        active: &mut BTreeSet<String>,
    ) -> Result<()> {
        if self.types.contains_key(name) {
            return Ok(());
        }
        if !active.insert(name.to_owned()) {
            bail!("module {name} instantiates itself");
        }
        let module = modules
            .get(name)
            .with_context(|| format!("missing module {name}"))?;
        for cell in module.cells.values() {
            self.visit(&cell.module_type, modules, active)?;
        }
        active.remove(name);
        let built = self.build_type(module, modules);
        self.types.insert(name.to_owned(), built);
        Ok(())
    }

    fn build_type(&self, module: &Module, modules: &BTreeMap<String, Module>) -> TypeNets {
        // The scope: own port wires, then every parent-side wire a connected child port names.
        let mut scope: Vec<(u64, u64)> = Vec::new();
        // `(first wire, len, port, port offset)`
        let mut port_runs: Vec<(u64, u64, u32, u64)> = Vec::new();
        for (index, port) in module.ports.values().enumerate() {
            let mut offset = 0u64;
            for run in port.bits.runs() {
                if let Run::Wires { first, len } = run {
                    scope.push((*first, first + u64::from(*len)));
                    port_runs.push((*first, u64::from(*len), index as u32, offset));
                }
                offset += run.len() as u64;
            }
        }
        let mut programs: Vec<Program> = Vec::with_capacity(module.cells.len());
        for cell in module.cells.values() {
            let child = &modules[&cell.module_type];
            for name in child.ports.keys() {
                for run in cell
                    .connections
                    .get(name)
                    .into_iter()
                    .flat_map(|b| b.runs().iter())
                {
                    if let Run::Wires { first, len } = run {
                        scope.push((*first, first + u64::from(*len)));
                    }
                }
            }
            programs.push(program(cell, child));
        }
        let scope = merge_ranges(scope);
        let universe = scope.last().map_or(0, |r| r.1);
        let mut dsu = RangeDsu::new(universe);
        for (lo, hi) in &scope {
            dsu.cut(*lo);
            dsu.cut(*hi);
        }
        for (first, len, _, _) in &port_runs {
            dsu.cut(*first);
            dsu.cut(first + len);
        }

        // Joins: only the shorts the child exports, over the parent ranges of the pins the program
        // reached.
        for ((cell, program), child_nets) in module.cells.values().zip(&programs).zip(
            module
                .cells
                .values()
                .map(|cell| &self.types[&cell.module_type]),
        ) {
            if child_nets.shorts.is_empty() {
                continue;
            }
            let child = &modules[&cell.module_type];
            let names: Vec<&String> = child.ports.keys().collect();
            let mut starts: HashMap<u32, Vec<u64>> = HashMap::new();
            let mut i = 0;
            while i < child_nets.shorts.len() {
                let head = child_nets.shorts[i];
                let mut j = i;
                // a group is one class: its first port range against each other one
                let mut members = vec![(head.port_a, head.offset_a, head.len)];
                while j < child_nets.shorts.len()
                    && (child_nets.shorts[j].port_a, child_nets.shorts[j].offset_a)
                        == (head.port_a, head.offset_a)
                {
                    let s = child_nets.shorts[j];
                    members.push((s.port_b, s.offset_b, s.len));
                    j += 1;
                }
                i = j;
                // clip to what the program reached
                let clipped: Vec<(u32, u64, u64)> = members
                    .iter()
                    .map(|&(port, offset, len)| {
                        let reached = program.reached[port as usize];
                        (port, offset, len.min(reached.saturating_sub(offset)))
                    })
                    .collect();
                let Some(hub) = clipped
                    .iter()
                    .copied()
                    .enumerate()
                    .max_by_key(|(k, (_, _, len))| (*len, std::cmp::Reverse(*k)))
                    .map(|(_, m)| m)
                    .filter(|m| m.2 > 0)
                else {
                    continue;
                };
                let mut ranges = |port: u32, offset: u64, len: u64| {
                    let bits = &cell.connections[names[port as usize]];
                    let at = starts.entry(port).or_insert_with(|| run_starts(bits));
                    wire_runs(bits, at, offset, len)
                };
                for &(port, offset, len) in &clipped {
                    if len == 0 || (port, offset) == (hub.0, hub.1) {
                        continue;
                    }
                    let (a, b) = (ranges(hub.0, hub.1, len), ranges(port, offset, len));
                    let (mut x, mut y) = (0usize, 0usize);
                    let (mut x_used, mut y_used) = (0u64, 0u64);
                    while x < a.len() && y < b.len() {
                        let take = (a[x].1 - x_used).min(b[y].1 - y_used);
                        dsu.join(a[x].0 + x_used, b[y].0 + y_used, take);
                        x_used += take;
                        y_used += take;
                        if x_used == a[x].1 {
                            x += 1;
                            x_used = 0;
                        }
                        if y_used == b[y].1 {
                            y += 1;
                            y_used = 0;
                        }
                    }
                }
            }
        }

        // Resolve once, keep the atoms of the scope, number the classes by first atom.
        let resolved = dsu.resolve();
        let in_scope = |wire: u64| {
            let at = scope.partition_point(|r| r.0 <= wire);
            at > 0 && wire < scope[at - 1].1
        };
        let mut class_map = vec![u32::MAX; resolved.classes() as usize];
        let mut atoms: Vec<Atom> = Vec::new();
        let mut widths: Vec<u64> = Vec::new();
        for atom in resolved.atoms() {
            if !in_scope(atom.first) {
                continue;
            }
            let class = &mut class_map[atom.class as usize];
            if *class == u32::MAX {
                *class = widths.len() as u32;
                widths.push(atom.len);
            }
            atoms.push(Atom {
                first: atom.first,
                len: atom.len,
                class: *class,
            });
        }
        let classes = widths.len() as u32;

        // Atoms by class.
        let mut class_start = vec![0u32; classes as usize + 1];
        for atom in &atoms {
            class_start[atom.class as usize + 1] += 1;
        }
        for c in 0..classes as usize {
            class_start[c + 1] += class_start[c];
        }
        let mut class_atoms = vec![0u32; atoms.len()];
        let mut fill = class_start.clone();
        for (i, atom) in atoms.iter().enumerate() {
            class_atoms[fill[atom.class as usize] as usize] = i as u32;
            fill[atom.class as usize] += 1;
        }

        // Port ranges by atom.
        let mut pieces: Vec<PortPiece> = Vec::new();
        for &(first, len, port, offset) in &port_runs {
            let mut at = atoms.partition_point(|a| a.first < first);
            while at < atoms.len() && atoms[at].first < first + len {
                pieces.push(PortPiece {
                    port,
                    offset: offset + (atoms[at].first - first),
                    atom: at as u32,
                });
                at += 1;
            }
        }
        pieces.sort_unstable_by_key(|p| (p.port, p.offset));
        let mut order: Vec<u32> = (0..pieces.len() as u32).collect();
        order.sort_by_key(|i| {
            let p = &pieces[*i as usize];
            (p.atom, p.port, p.offset)
        });
        let mut by_atom_start = vec![0u32; atoms.len() + 1];
        for p in &pieces {
            by_atom_start[p.atom as usize + 1] += 1;
        }
        for a in 0..atoms.len() {
            by_atom_start[a + 1] += by_atom_start[a];
        }

        // Exported shorts: per class, its first port range against each other one.
        let mut shorts = Vec::new();
        for class in 0..classes {
            let mut first: Option<(u32, u64)> = None;
            for &atom in &class_atoms
                [class_start[class as usize] as usize..class_start[class as usize + 1] as usize]
            {
                let range = by_atom_start[atom as usize] as usize
                    ..by_atom_start[atom as usize + 1] as usize;
                for &index in &order[range] {
                    let p = &pieces[index as usize];
                    match first {
                        None => first = Some((p.port, p.offset)),
                        Some((port_a, offset_a)) => shorts.push(PortShort {
                            port_a,
                            offset_a,
                            port_b: p.port,
                            offset_b: p.offset,
                            len: widths[class as usize],
                        }),
                    }
                }
            }
        }

        // Cells: split each attached range at the atoms of this type.
        let class_at = |wire: u64| {
            let at = atoms.partition_point(|a| a.first <= wire) - 1;
            (at, wire - atoms[at].first)
        };
        let mut touched_ranges: Vec<Vec<(u64, u64)>> = vec![Vec::new(); classes as usize];
        let mut cells = Vec::with_capacity(module.cells.len());
        for ((name, cell), program) in module.cells.iter().zip(programs) {
            let child = &self.types[&cell.module_type];
            let mut attach = Vec::with_capacity(program.pieces.len());
            // child pin ranges: (class, lo, hi)
            let mut pins: Vec<(u32, u64, u64)> = Vec::new();
            for &(port, port_offset, len, wire) in &program.pieces {
                let (mut done, mut at_wire) = (0u64, wire);
                while done < len {
                    let (index, offset) = class_at(at_wire);
                    let atom = &atoms[index];
                    let take = (len - done).min(atom.len - offset);
                    attach.push(Attach {
                        port,
                        port_offset: port_offset + done,
                        len: take,
                        class: atom.class,
                        class_offset: offset,
                        wire: at_wire,
                    });
                    touched_ranges[atom.class as usize].push((offset, offset + take));
                    done += take;
                    at_wire += take;
                }
                for (_, seg_len, class, class_offset) in child.port_range(port, port_offset, len) {
                    pins.push((class, class_offset, class_offset + seg_len));
                }
            }
            pins.sort_unstable();
            let mut attached = 0u64;
            let mut at = 0;
            while at < pins.len() {
                let class = pins[at].0;
                let mut ranges = Vec::new();
                while at < pins.len() && pins[at].0 == class {
                    ranges.push((pins[at].1, pins[at].2));
                    at += 1;
                }
                attached += child.touched[class as usize].overlap(&merge_ranges(ranges));
            }
            cells.push(CellNets {
                name: name.clone(),
                module_type: cell.module_type.clone(),
                attach,
                error: program.error,
                new_nets: child.touched_bits() - attached,
            });
        }
        let touched: Vec<Touched> = touched_ranges
            .into_iter()
            .zip(&widths)
            .map(|(ranges, width)| Touched::from_ranges(merge_ranges(ranges), *width))
            .collect();
        let touched_total = touched.iter().zip(&widths).map(|(t, w)| t.count(*w)).sum();
        let by_atom: Vec<u32> = order;
        TypeNets {
            atoms,
            classes,
            widths,
            touched,
            cells,
            shorts,
            pieces,
            by_atom_start,
            by_atom,
            class_start,
            class_atoms,
            touched_total,
        }
    }

    /// The net a wire of a placement belongs to, by walking placements upward while its net is
    /// attached to a pin of the parent. `placement` lists cell indices from the top.
    pub fn global_net(&self, placement: &[usize], wire: u64) -> Result<GlobalNet> {
        let mut chain = vec![&self.types[&self.top]];
        for &cell in placement {
            let parent = chain.last().expect("chain starts at the top");
            let cell = parent
                .cells
                .get(cell)
                .context("placement names a missing cell")?;
            chain.push(&self.types[&cell.module_type]);
        }
        let mut depth = placement.len();
        let Some((mut class, mut offset)) = chain[depth].class_of_wire(wire) else {
            return Ok(GlobalNet {
                placement: placement.to_vec(),
                class: NetClass::Isolated(wire),
            });
        };
        while depth > 0 {
            let cell = &chain[depth - 1].cells[placement[depth - 1]];
            match cell.parent_net(chain[depth], class, offset) {
                Some((parent_class, parent_offset)) => {
                    class = parent_class;
                    offset = parent_offset;
                    depth -= 1;
                }
                None => break,
            }
        }
        Ok(GlobalNet {
            placement: placement[..depth].to_vec(),
            class: NetClass::Class(class, offset),
        })
    }

    /// Times each type is placed in the whole design, counted without expanding (the top once).
    pub fn placements(&self) -> BTreeMap<&str, u128> {
        placements(
            &self.top,
            self.types
                .iter()
                .map(|(n, t)| (n.as_str(), t.cells.iter().map(|c| c.module_type.as_str()))),
        )
    }

    pub fn summary(&self) -> NetSummary {
        let mut flat: u128 = u128::from(self.types[&self.top].touched_bits());
        let placed = self.placements();
        for (name, nets) in &self.types {
            let placements = placed.get(name.as_str()).copied().unwrap_or(0);
            let born: u128 = nets.cells.iter().map(|c| u128::from(c.new_nets)).sum();
            flat = flat.saturating_add(placements.saturating_mul(born));
        }
        NetSummary {
            module_types: self.types.len(),
            net_classes: self.types.values().map(TypeNets::bits).sum(),
            bundles: self.types.values().map(|t| u64::from(t.classes)).sum(),
            unique_net_work: self.types.values().map(TypeNets::work).sum(),
            bit_work: self.types.values().map(TypeNets::bit_work).sum(),
            flat_nets: flat,
        }
    }

    /// Stage-timing marks beside the `block_tree` lines, from the classes alone (no expansion).
    pub fn report(&self) {
        let s = self.summary();
        fabric_model::stage_timing::mark(&format!(
            "block_tree_nets module_types={} net_classes={} bundles={} unique_net_work={} bit_work={} flat_nets={}",
            s.module_types, s.net_classes, s.bundles, s.unique_net_work, s.bit_work, s.flat_nets
        ));
        for (name, t) in &self.types {
            if !t.cells.is_empty() {
                fabric_model::stage_timing::mark(&format!(
                    "block_tree_type_nets {name} atoms={} bundles={} bits={} attachments={} shorts={} touched={}",
                    t.atoms.len(),
                    t.classes,
                    t.bits(),
                    t.attachments(),
                    t.shorts.len(),
                    t.touched_bits()
                ));
            }
        }
    }
}

/// Times each type is placed in the whole design, from the type names each type's cells place.
fn placements<'a, C: Iterator<Item = &'a str>>(
    top: &'a str,
    types: impl Iterator<Item = (&'a str, C)>,
) -> BTreeMap<&'a str, u128> {
    let cells: BTreeMap<&str, Vec<&str>> = types.map(|(n, c)| (n, c.collect())).collect();
    fn height<'a>(
        cells: &BTreeMap<&'a str, Vec<&'a str>>,
        name: &'a str,
        memo: &mut HashMap<&'a str, usize>,
    ) -> usize {
        if let Some(h) = memo.get(name) {
            return *h;
        }
        let h = cells[name]
            .iter()
            .map(|c| height(cells, c, memo) + 1)
            .max()
            .unwrap_or(0);
        memo.insert(name, h);
        h
    }
    let mut memo = HashMap::new();
    let mut order: Vec<&str> = cells.keys().copied().collect();
    order.sort_by_key(|name| std::cmp::Reverse(height(&cells, name, &mut memo)));
    let mut counts: BTreeMap<&str, u128> = BTreeMap::new();
    counts.insert(top, 1);
    for name in order {
        let count = counts.get(name).copied().unwrap_or(0);
        for cell in &cells[name] {
            let entry = counts.entry(cell).or_insert(0);
            *entry = entry.saturating_add(count);
        }
    }
    counts
}

impl NetClasses {
    /// The old per-bit builder, kept as the oracle of the law test: [`NetClasses::expand`] of the
    /// bundle form equals it. Tests only; it visits every bit.
    #[doc(hidden)]
    pub fn build_per_bit(top: &str, modules: &BTreeMap<String, Module>) -> Result<per_bit::PerBit> {
        per_bit::build(top, modules)
    }

    /// Today's per-bit structure, from the bundles: the wires of each scope, the class of each
    /// wire numbered by first appearance in wire order, the touched classes and every cell's bind
    /// program as steps. The flat path replays it; nothing on the term track calls it.
    pub fn expand(&self) -> per_bit::PerBit {
        struct Scope {
            wires: Vec<u64>,
            class_of: Vec<u32>,
            classes: u32,
            touched: Vec<bool>,
        }
        let scopes: BTreeMap<&str, Scope> = self
            .types
            .iter()
            .map(|(name, nets)| {
                let mut base = Vec::with_capacity(nets.widths.len());
                let mut total = 0u64;
                for width in &nets.widths {
                    base.push(total);
                    total += width;
                }
                let mut ids = vec![u32::MAX; total as usize];
                let mut next = 0u32;
                let mut wires = Vec::new();
                let mut class_of = Vec::new();
                for atom in &nets.atoms {
                    for k in 0..atom.len {
                        let id = &mut ids[(base[atom.class as usize] + k) as usize];
                        if *id == u32::MAX {
                            *id = next;
                            next += 1;
                        }
                        wires.push(atom.first + k);
                        class_of.push(*id);
                    }
                }
                let mut touched = vec![false; next as usize];
                for (class, t) in nets.touched.iter().enumerate() {
                    let width = nets.widths[class];
                    for offset in 0..width {
                        if t.contains(offset) {
                            touched[ids[(base[class] + offset) as usize] as usize] = true;
                        }
                    }
                }
                (
                    name.as_str(),
                    Scope {
                        wires,
                        class_of,
                        classes: next,
                        touched,
                    },
                )
            })
            .collect();
        let types = self
            .types
            .iter()
            .map(|(name, nets)| {
                let scope = &scopes[name.as_str()];
                let cells = nets
                    .cells
                    .iter()
                    .map(|cell| {
                        let child = &self.types[&cell.module_type];
                        let child_scope = &scopes[cell.module_type.as_str()];
                        let mut steps = Vec::new();
                        let mut pins = BTreeMap::new();
                        for a in &cell.attach {
                            for k in 0..a.len {
                                let child_wire = child
                                    .port_wire(a.port, a.port_offset + k)
                                    .expect("an attached port position holds a wire");
                                let c = child_scope
                                    .wires
                                    .binary_search(&child_wire)
                                    .expect("child scope holds its port wires")
                                    as u32;
                                let p = scope
                                    .wires
                                    .binary_search(&(a.wire + k))
                                    .expect("scope holds the wire")
                                    as u32;
                                steps.push((c, p));
                                pins.insert(
                                    child_scope.class_of[c as usize],
                                    scope.class_of[p as usize],
                                );
                            }
                        }
                        per_bit::CellNets {
                            name: cell.name.clone(),
                            module_type: cell.module_type.clone(),
                            steps,
                            error: cell.error.clone(),
                            pins,
                            new_nets: cell.new_nets as u32,
                        }
                    })
                    .collect();
                (
                    name.clone(),
                    per_bit::TypeNets {
                        wires: scope.wires.clone(),
                        class_of: scope.class_of.clone(),
                        classes: scope.classes,
                        touched: scope.touched.clone(),
                        cells,
                    },
                )
            })
            .collect();
        per_bit::PerBit {
            top: self.top.clone(),
            types,
        }
    }
}

/// The per-bit form of the net classes: one class per wire bit. The flat path replays it, and the
/// old builder that produced it directly is the law-test oracle.
pub mod per_bit {
    use super::{placements, StepError};
    use anyhow::{bail, Context, Result};
    use fabric_design::ir::{Bit, Module};
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    /// How one cell attaches to its parent.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct CellNets {
        pub name: String,
        pub module_type: String,
        /// Per connected port bit, ports in name order: (wire index in the child type, wire index in
        /// the parent type). This is the join sequence of the flat walk, as local indices.
        pub steps: Vec<(u32, u32)>,
        /// Set when the program stops early; the flat walk fails at this cell.
        pub error: Option<StepError>,
        /// Child local class attached here, mapped to the parent's local class it joins.
        pub pins: BTreeMap<u32, u32>,
        /// Touched classes of the child that are not attached here: each is a net born in a placement.
        pub new_nets: u32,
    }

    /// The local net structure of one module type, one class per wire bit.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct TypeNets {
        /// Sorted wire numbers of this scope: own port wires and the parent-side bits of its cells.
        pub wires: Vec<u64>,
        /// Local class of each wire, parallel to `wires`.
        pub class_of: Vec<u32>,
        pub classes: u32,
        /// Per class: it holds a child pin (so the flat walk touches it from inside this body).
        pub touched: Vec<bool>,
        pub cells: Vec<CellNets>,
    }

    impl TypeNets {
        pub fn class_of_wire(&self, wire: u64) -> Option<u32> {
            self.wires
                .binary_search(&wire)
                .ok()
                .map(|index| self.class_of[index])
        }
        pub fn touched_classes(&self) -> usize {
            self.touched.iter().filter(|t| **t).count()
        }
        pub fn joins(&self) -> usize {
            self.cells.iter().map(|c| c.steps.len()).sum()
        }
        /// Wires plus joins: the work of unioning this type once.
        pub fn work(&self) -> usize {
            self.wires.len() + self.joins()
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PerBit {
        pub top: String,
        pub types: BTreeMap<String, TypeNets>,
    }

    /// The numbers the per-bit form gives, to equal the bundle form's.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Summary {
        pub module_types: usize,
        pub net_classes: u64,
        pub unique_net_work: usize,
        pub flat_nets: u128,
    }

    impl PerBit {
        pub fn summary(&self) -> Summary {
            let mut flat: u128 = self.types[&self.top].touched_classes() as u128;
            let placed = placements(
                &self.top,
                self.types
                    .iter()
                    .map(|(n, t)| (n.as_str(), t.cells.iter().map(|c| c.module_type.as_str()))),
            );
            for (name, nets) in &self.types {
                let placements = placed.get(name.as_str()).copied().unwrap_or(0);
                let born: u128 = nets.cells.iter().map(|c| u128::from(c.new_nets)).sum();
                flat = flat.saturating_add(placements.saturating_mul(born));
            }
            Summary {
                module_types: self.types.len(),
                net_classes: self.types.values().map(|t| u64::from(t.classes)).sum(),
                unique_net_work: self.types.values().map(TypeNets::work).sum(),
                flat_nets: flat,
            }
        }
    }

    struct Dsu(Vec<u32>);
    impl Dsu {
        fn find(&mut self, mut x: u32) -> u32 {
            while self.0[x as usize] != x {
                let up = self.0[self.0[x as usize] as usize];
                self.0[x as usize] = up;
                x = up;
            }
            x
        }
        fn union(&mut self, a: u32, b: u32) {
            let (a, b) = (self.find(a), self.find(b));
            if a != b {
                self.0[b as usize] = a;
            }
        }
    }

    pub(super) fn build(top: &str, modules: &BTreeMap<String, Module>) -> Result<PerBit> {
        let mut out = PerBit {
            top: top.to_owned(),
            types: BTreeMap::new(),
        };
        let mut active = BTreeSet::new();
        visit(&mut out, top, modules, &mut active)?;
        Ok(out)
    }

    fn visit(
        out: &mut PerBit,
        name: &str,
        modules: &BTreeMap<String, Module>,
        active: &mut BTreeSet<String>,
    ) -> Result<()> {
        if out.types.contains_key(name) {
            return Ok(());
        }
        if !active.insert(name.to_owned()) {
            bail!("module {name} instantiates itself");
        }
        let module = modules
            .get(name)
            .with_context(|| format!("missing module {name}"))?;
        for cell in module.cells.values() {
            visit(out, &cell.module_type, modules, active)?;
        }
        active.remove(name);
        let built = build_type(out, module, modules);
        out.types.insert(name.to_owned(), built);
        Ok(())
    }

    fn build_type(out: &PerBit, module: &Module, modules: &BTreeMap<String, Module>) -> TypeNets {
        // The scope: own port wires, then every parent-side wire a connected child port names.
        let mut wires: Vec<u64> = Vec::new();
        for port in module.ports.values() {
            for bit in port.bits.iter() {
                if let Bit::Wire(w) = bit {
                    wires.push(w);
                }
            }
        }
        for cell in module.cells.values() {
            let child = &modules[&cell.module_type];
            for name in child.ports.keys() {
                for bit in cell
                    .connections
                    .get(name)
                    .into_iter()
                    .flat_map(|b| b.iter())
                {
                    if let Bit::Wire(w) = bit {
                        wires.push(w);
                    }
                }
            }
        }
        wires.sort_unstable();
        wires.dedup();
        let index = |w: u64| wires.binary_search(&w).expect("scope holds the wire") as u32;

        let mut dsu = Dsu((0..wires.len() as u32).collect());
        let mut pseudo: HashMap<(usize, u32), u32> = HashMap::new();
        let mut built = Vec::with_capacity(module.cells.len());
        for (cell_index, (cell_name, cell)) in module.cells.iter().enumerate() {
            let child_type = &out.types[&cell.module_type];
            let child = &modules[&cell.module_type];
            let mut steps = Vec::new();
            let mut error = None;
            'ports: for (port_name, port) in &child.ports {
                let Some(parent_bits) = cell
                    .connections
                    .get(port_name)
                    .filter(|bits| !bits.is_empty())
                else {
                    continue;
                };
                if parent_bits.len() != port.bits.len() {
                    error = Some(StepError::WrongWidth(port_name.clone()));
                    break;
                }
                for (child_bit, parent_bit) in port.bits.iter().zip(parent_bits.iter()) {
                    let Bit::Wire(child_wire) = child_bit else {
                        error = Some(StepError::ConstantChild);
                        break 'ports;
                    };
                    let Bit::Wire(parent_wire) = parent_bit else {
                        error = Some(StepError::ConstantParent);
                        break 'ports;
                    };
                    let child_index = child_type
                        .wires
                        .binary_search(&child_wire)
                        .expect("child scope holds its port wires")
                        as u32;
                    let parent_index = index(parent_wire);
                    steps.push((child_index, parent_index));
                    let class = child_type.class_of[child_index as usize];
                    let next = dsu.0.len() as u32;
                    let node = *pseudo.entry((cell_index, class)).or_insert_with(|| {
                        dsu.0.push(next);
                        next
                    });
                    dsu.union(parent_index, node);
                }
            }
            built.push((cell_name.clone(), cell.module_type.clone(), steps, error));
        }

        // Dense class numbers in wire order; every pin node shares a class with a wire.
        let mut dense: HashMap<u32, u32> = HashMap::new();
        let mut class_of = Vec::with_capacity(wires.len());
        for i in 0..wires.len() as u32 {
            let root = dsu.find(i);
            let next = dense.len() as u32;
            class_of.push(*dense.entry(root).or_insert(next));
        }
        let classes = dense.len() as u32;
        let mut touched = vec![false; classes as usize];
        let mut pins: Vec<BTreeMap<u32, u32>> = vec![BTreeMap::new(); built.len()];
        for (&(cell_index, child_class), &node) in &pseudo {
            let class = dense[&dsu.find(node)];
            touched[class as usize] = true;
            pins[cell_index].insert(child_class, class);
        }
        let cells = built
            .into_iter()
            .zip(pins)
            .map(|((name, module_type, steps, error), pins)| {
                let child = &out.types[&module_type];
                let attached = pins
                    .keys()
                    .filter(|class| child.touched[**class as usize])
                    .count();
                CellNets {
                    new_nets: (child.touched_classes() - attached) as u32,
                    name,
                    module_type,
                    steps,
                    error,
                    pins,
                }
            })
            .collect();
        TypeNets {
            wires,
            class_of,
            classes,
            touched,
            cells,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modules(value: serde_json::Value) -> BTreeMap<String, Module> {
        serde_json::from_value(value).unwrap()
    }

    /// The law: the bundle form expanded equals the old per-bit builder, and the summaries agree.
    fn law(modules: &BTreeMap<String, Module>) -> NetClasses {
        let nets = NetClasses::build("top", modules).unwrap();
        let per_bit = NetClasses::build_per_bit("top", modules).unwrap();
        assert_eq!(nets.expand(), per_bit);
        let (a, b) = (nets.summary(), per_bit.summary());
        assert_eq!(a.net_classes, b.net_classes);
        assert_eq!(a.bit_work, b.unique_net_work as u64);
        assert_eq!(a.flat_nets, b.flat_nets);
        nets
    }

    fn range(first: u64, len: u64) -> Vec<u64> {
        (first..first + len).collect()
    }

    #[test]
    fn nets_resolve_through_placements() {
        // leaf: wire 2 on ports a and b (aliased), wire 3 on c. mid wires two leaves in series
        // through wire 5 and exposes wire 4.
        let modules = modules(serde_json::json!({
            "top": {"ports": {"p": {"direction": "inout", "bits": [4]}}, "cells": {
                "m": {"type": "mid", "connections": {"p": [4]}}}},
            "mid": {"ports": {"p": {"direction": "inout", "bits": [4]}}, "cells": {
                "x": {"type": "leaf", "connections": {"a": [4], "c": [5]}},
                "y": {"type": "leaf", "connections": {"a": [5], "c": [6]}}}},
            "leaf": {"ports": {
                "a": {"direction": "inout", "bits": [2]},
                "b": {"direction": "inout", "bits": [2]},
                "c": {"direction": "inout", "bits": [3]}}},
        }));
        let nets = law(&modules);
        assert_eq!(nets.types["leaf"].classes, 2);
        assert_eq!(nets.types["leaf"].touched_bits(), 0);
        // mid: wire 4 and wires 5 and 6 (one atom of two nets, nothing joins them)
        assert_eq!(nets.types["mid"].classes, 2);
        assert_eq!(nets.types["mid"].bits(), 3);
        // x's c (wire 3) and y's a (wire 2) meet in mid's wire 5, born in the placement of m.
        let x_c = nets.global_net(&[0, 0], 3).unwrap();
        assert_eq!(x_c, nets.global_net(&[0, 1], 2).unwrap());
        assert_eq!(x_c.placement, vec![0]);
        // x's a is mid's wire 4, which is the top's wire 4: born at the top.
        let x_a = nets.global_net(&[0, 0], 2).unwrap();
        assert_ne!(x_a, x_c);
        assert_eq!(x_a, nets.global_net(&[0], 4).unwrap());
        assert!(x_a.placement.is_empty());
    }

    #[test]
    fn shorted_pins_join_the_parent_wires() {
        // `short` aliases its ports a and b to one wire, so wires 4 and 5 attached to them are one net.
        let modules = modules(serde_json::json!({
            "top": {"cells": {"s": {"type": "short", "connections": {"a": [4], "b": [5]}}}},
            "short": {"ports": {
                "a": {"direction": "inout", "bits": [2]},
                "b": {"direction": "inout", "bits": [2]}}},
        }));
        let nets = law(&modules);
        assert_eq!(nets.types["short"].shorts.len(), 1);
        assert_eq!(nets.types["top"].classes, 1);
        assert_eq!(nets.types["top"].atoms.len(), 2);
        assert_eq!(nets.types["top"].cells[0].attach.len(), 2);
    }

    /// A feed-through of 8 nets joins two parent ranges position-wise, whatever their runs.
    #[test]
    fn a_wide_feed_through_joins_its_parent_ranges() {
        let mut value = serde_json::json!({
            "top": {"cells": {"s": {"type": "short", "connections": {
                "a": range(100, 8), "b": range(200, 8)}}}},
            "short": {"ports": {
                "a": {"direction": "inout", "bits": range(10, 8)},
                "b": {"direction": "inout", "bits": range(10, 8)}}},
        });
        let nets = law(&modules(value.clone()));
        // one bundle of 8 nets over two atoms
        assert_eq!(nets.types["top"].classes, 1);
        assert_eq!(nets.types["top"].atoms.len(), 2);
        assert_eq!(nets.types["top"].bits(), 8);
        // b is the two halves swapped: the join is position-wise, so the atoms split in halves
        let mut swapped: Vec<u64> = range(204, 4);
        swapped.extend(range(200, 4));
        value["top"]["cells"]["s"]["connections"]["b"] = serde_json::json!(swapped);
        let nets = law(&modules(value));
        assert_eq!(nets.types["top"].classes, 2);
        assert_eq!(nets.types["top"].atoms.len(), 4);
        assert_eq!(nets.types["top"].bits(), 8);
    }

    /// A child with no feed-through cuts nothing in the parent, whatever its body does.
    #[test]
    fn a_child_without_a_feed_through_cuts_nothing() {
        let mut leaf_ports = serde_json::Map::new();
        let mut bit_cells = serde_json::Map::new();
        for i in 0..8u64 {
            leaf_ports.insert(
                format!("a{i}"),
                serde_json::json!({"direction": "inout", "bits": [10 + i]}),
            );
            bit_cells.insert(
                format!("x{i}"),
                serde_json::json!({"type": "leaf", "connections": {format!("a{i}"): [10 + i]}}),
            );
        }
        let modules = modules(serde_json::json!({
            "top": {"cells": {"m": {"type": "mid", "connections": {"p": range(100, 8)}}}},
            "mid": {"ports": {"p": {"direction": "inout", "bits": range(10, 8)}}, "cells": bit_cells},
            "leaf": {"ports": leaf_ports},
        }));
        let nets = law(&modules);
        // mid's body touches its eight wires one by one, and its parent sees one atom of eight nets
        assert_eq!(nets.types["mid"].classes, 1);
        assert_eq!(nets.types["mid"].atoms.len(), 1);
        assert_eq!(nets.types["top"].classes, 1);
        assert_eq!(nets.types["top"].atoms.len(), 1);
        assert_eq!(nets.types["top"].bits(), 8);
        assert_eq!(nets.types["top"].touched, vec![Touched::All]);
    }

    /// A port connected only in part: a shorted pair of which one port is left open joins nothing.
    #[test]
    fn a_partly_connected_port_joins_only_what_it_reaches() {
        let modules = modules(serde_json::json!({
            "top": {"cells": {
                "open": {"type": "short", "connections": {"a": range(100, 8)}},
                "closed": {"type": "short", "connections": {"a": range(200, 8), "b": range(300, 8)}}}},
            "short": {"ports": {
                "a": {"direction": "inout", "bits": range(10, 8)},
                "b": {"direction": "inout", "bits": range(10, 8)}}},
        }));
        let nets = law(&modules);
        // the open cell attaches one port range; the closed one joins its two ranges
        assert_eq!(nets.types["top"].cells[1].name, "open");
        assert_eq!(nets.types["top"].cells[1].attach.len(), 1);
        assert_eq!(nets.types["top"].cells[0].attach.len(), 2);
        assert_eq!(nets.types["top"].classes, 2);
        assert_eq!(nets.types["top"].bits(), 16);
    }

    /// The same errors at the same cells as the per-bit walk, with the same partial program.
    #[test]
    fn errors_stop_at_the_same_cell_and_bit_as_the_per_bit_walk() {
        let short = serde_json::json!({"ports": {
            "a": {"direction": "inout", "bits": range(2, 4)},
            "b": {"direction": "inout", "bits": range(2, 4)}}});
        for (a, b, error, reached) in [
            // a constant on the parent side of a, after two bits
            (
                serde_json::json!([6, 7, "0", 8]),
                serde_json::json!([10, 11, 12, 13]),
                Some(StepError::ConstantParent),
                2,
            ),
            // a constant on the parent side of b: a is joined in full, b for two bits
            (
                serde_json::json!([6, 7, 8, 9]),
                serde_json::json!([10, 11, "1", 13]),
                Some(StepError::ConstantParent),
                6,
            ),
            // a wrong width
            (
                serde_json::json!([6, 7, 8]),
                serde_json::json!([10, 11, 12, 13]),
                Some(StepError::WrongWidth("a".into())),
                0,
            ),
            // no error
            (
                serde_json::json!([6, 7, 8, 9]),
                serde_json::json!([10, 11, 12, 13]),
                None,
                8,
            ),
        ] {
            let modules = modules(serde_json::json!({
                "top": {"cells": {"s": {"type": "short", "connections": {"a": a, "b": b}}}},
                "short": short,
            }));
            let nets = law(&modules);
            let cell = &nets.types["top"].cells[0];
            assert_eq!(cell.error, error);
            assert_eq!(cell.attach.iter().map(|a| a.len).sum::<u64>(), reached);
        }
        // a constant on the child side, before the parent's
        let modules = modules(serde_json::json!({
            "top": {"cells": {"s": {"type": "leaf", "connections": {"a": ["0", 5]}}}},
            "leaf": {"ports": {"a": {"direction": "inout", "bits": ["1", 2]}}},
        }));
        let nets = law(&modules);
        assert_eq!(
            nets.types["top"].cells[0].error,
            Some(StepError::ConstantChild)
        );
    }

    #[test]
    fn a_constant_stops_the_program_at_the_side_it_is_on() {
        let modules = modules(serde_json::json!({
            "top": {"cells": {"s": {"type": "leaf", "connections": {"a": ["0"]}}}},
            "leaf": {"ports": {"a": {"direction": "inout", "bits": [2]}}},
        }));
        let nets = law(&modules);
        assert_eq!(
            nets.types["top"].cells[0].error,
            Some(StepError::ConstantParent)
        );
    }

    /// `global_net` across three levels, with an offset that survives each level, and a net that
    /// stops at the level it is born.
    #[test]
    fn global_net_walks_three_levels_with_an_offset() {
        let modules = modules(serde_json::json!({
            "top": {"ports": {"p": {"direction": "inout", "bits": range(10, 4)}}, "cells": {
                "m": {"type": "mid", "connections": {"p": range(10, 4)}}}},
            "mid": {"ports": {"p": {"direction": "inout", "bits": range(20, 4)}}, "cells": {
                "l": {"type": "leaf", "connections": {"r": range(20, 4), "s": range(24, 4)}}}},
            "leaf": {"ports": {
                "r": {"direction": "inout", "bits": range(30, 4)},
                "s": {"direction": "inout", "bits": range(40, 4)}}},
        }));
        let nets = law(&modules);
        // leaf wire 32 is offset 2 of r, mid wire 22, top wire 12
        let down = nets.global_net(&[0, 0], 32).unwrap();
        assert!(down.placement.is_empty());
        assert_eq!(down, nets.global_net(&[], 12).unwrap());
        assert!(matches!(down.class, NetClass::Class(_, 2)));
        // s is attached to mid wires 24.. that no port of mid exposes: born in the placement of m
        let born = nets.global_net(&[0, 0], 41).unwrap();
        assert_eq!(born.placement, vec![0]);
        assert_eq!(born, nets.global_net(&[0], 25).unwrap());
        assert!(matches!(born.class, NetClass::Class(_, 1)));
        // a wire outside the scope is its own net
        assert_eq!(
            nets.global_net(&[0], 99).unwrap().class,
            NetClass::Isolated(99)
        );
    }

    /// The bundle form agrees with the per-bit builder on random bodies: aliased ports, repeated
    /// bits, overlapping connections, shifts.
    #[test]
    fn law_on_random_bodies() {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % bound
        };
        let bits = move |n: u64, base: u64, span: u64, next: &mut dyn FnMut(u64) -> u64| {
            let mut out: Vec<u64> = Vec::new();
            while (out.len() as u64) < n {
                let first = base + next(span);
                let len = (1 + next(4)).min(n - out.len() as u64);
                out.extend(first..first + len);
            }
            out
        };
        for _ in 0..300 {
            let (a, b) = (1 + next(6), 1 + next(6));
            let leaf = serde_json::json!({"ports": {
                "a": {"direction": "inout", "bits": bits(a, 2, 8, &mut next)},
                "b": {"direction": "inout", "bits": bits(b, 2, 8, &mut next)}}});
            let mid = serde_json::json!({
            "ports": {"p": {"direction": "inout", "bits": bits(4, 20, 6, &mut next)}},
            "cells": {
                "x": {"type": "leaf", "connections": {
                    "a": bits(a, 20, 10, &mut next), "b": bits(b, 20, 10, &mut next)}},
                "y": {"type": "leaf", "connections": {
                    "a": bits(a, 20, 10, &mut next), "b": bits(b, 20, 10, &mut next)}},
            }});
            let modules = modules(serde_json::json!({
                "top": {"cells": {
                    "m": {"type": "mid", "connections": {"p": bits(4, 50, 12, &mut next)}},
                    "n": {"type": "mid", "connections": {"p": bits(4, 50, 12, &mut next)}}}},
                "mid": mid,
                "leaf": leaf,
            }));
            law(&modules);
        }
    }
}
