//! The native structural front end (RT-ARCH-814 step 2): the same elaborated modules and source
//! declarations the Yosys path produces, built by evaluating the term IR per (module, parameters).
//!
//! The default front end in `Elaborator::elaborate` (`COMPUTWIN_FRONTEND=yosys` forces Yosys);
//! Yosys stays the oracle and the fallback. A design with a module outside the subset takes the
//! Yosys path as a whole ([`Outcome::Fallback`] names the construct and the module).
//!
//! Contract reproduced (see `elaborate.rs`): derived module names (`$paramod...`, hashed when
//! the parameter text is over 60 characters) and `hdlname`, `parameter_default_values`, ports
//! (direction, bits, offset, upto), cells (type, connections, `module_not_derived`, `src`),
//! netnames (wires, localparams, generate genvar copies, with `src` and attributes), `genblkN`
//! numbering of unnamed generate blocks, and the design-rule errors: an undefined module under a
//! live generate branch, unknown `rt_*` attributes, behavioural nodes outside blackboxes,
//! `assign #delay`/`specify`, duplicate modules and cells. Bit numbers are not Yosys's; they are assigned
//! first-use over ports, cells and netnames, which preserves the net partition (see
//! [`canonical_bits`]).
use crate::elaborate::YosysFailure;
use crate::project::{ParameterValue, Project};
use crate::ranges::RangeDsu;
use crate::terms::*;
use crate::veval::*;
use crate::vlex::{Pre, TK};
use crate::vparse::{parse_file, Diag, Parsed};
use anyhow::anyhow;
use fabric_design::ir::{
    Bit, Bits, Cell, CellDeclaration, GenerateDeclaration, Module, ModuleDeclaration, Net, Port,
    Run,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

pub enum Outcome {
    Done(Box<Native>),
    /// The design (or an evaluation) is outside what the native reader reproduces.
    Fallback(String),
    /// An error the Yosys path reports with the same text.
    Failed(anyhow::Error),
}

pub struct Native {
    pub modules: BTreeMap<String, Module>,
    pub declarations: BTreeMap<String, ModuleDeclaration>,
    /// Every file read (sources and includes), real paths.
    pub read_files: Vec<PathBuf>,
    pub terms: TermTable,
    /// `Children(t)` per derived module name.
    pub children: BTreeMap<String, Children>,
    /// The term of each derived module, its children by term and what each was elaborated from.
    pub term_of: BTreeMap<String, TermId>,
    pub children_by_term: BTreeMap<TermId, Children>,
    pub provenance: BTreeMap<String, Provenance>,
    /// The parsed modules, with each item's dependence set.
    pub defs: Vec<ModuleDef>,
    pub files: Vec<String>,
    /// Seconds spent reading and parsing every source, and elaborating from the top.
    pub parse_secs: f64,
    pub elaborate_secs: f64,
}

impl Native {
    /// The term view of this elaboration. Moves the parsed bodies, the term table, the children
    /// and the provenance out of `self`; `modules` and `declarations` stay.
    pub fn term_design(&mut self, top: &str) -> TermDesign {
        let defs = std::mem::take(&mut self.defs);
        let by_name: HashMap<&str, usize> = defs
            .iter()
            .enumerate()
            .map(|(i, d)| (&*d.name, i))
            .collect();
        let term_of = std::mem::take(&mut self.term_of);
        let terms = std::mem::take(&mut self.terms);
        let def_index = term_of
            .values()
            .map(|t| (*t, by_name[&*terms.get(*t).module]))
            .collect();
        drop(by_name);
        TermDesign {
            name_of: term_of.iter().map(|(n, t)| (*t, n.clone())).collect(),
            top: term_of[top],
            children: std::mem::take(&mut self.children_by_term),
            def_index,
            term_of,
            terms,
            defs,
            files: self.files.clone(),
            provenance: std::mem::take(&mut self.provenance),
        }
    }
}

// ---- SHA-1 (Yosys names a long derived module by the hash of its parameter text) ----------

pub fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

fn bit_string(v: &Val) -> String {
    (0..v.w)
        .rev()
        .map(|i| if v.bit(i) { '1' } else { '0' })
        .collect()
}

/// How Yosys prints one parameter in a derived module name.
fn param_text(v: &Val) -> String {
    if v.st {
        format!("t{}'{}", v.w, bit_string(v))
    } else {
        format!("{}{}'{}", if v.s { "s" } else { "" }, v.w, bit_string(v))
    }
}

/// The derived module name for explicit overrides, in parameter declaration order.
pub fn derived_name(module: &str, overrides: &[(Name, Val)]) -> String {
    if overrides.is_empty() {
        return module.to_owned();
    }
    let info: String = overrides
        .iter()
        .map(|(n, v)| format!("\\{n}={}", param_text(v)))
        .collect();
    if info.len() > 60 {
        format!("$paramod${}\\{module}", sha1_hex(info.as_bytes()))
    } else {
        format!("$paramod\\{module}{info}")
    }
}

fn one32() -> Value {
    Value::String("00000000000000000000000000000001".into())
}

// ---- item provenance ---------------------------------------------------------------------------

/// The index path of a body item: its index in `ModuleDef::body`, then for each level of nesting
/// the block number (a family's one block is 0; a choice's `then` is 0 and `otherwise` 1; a case's
/// is its arm index) and the item's index in that block. See [`item_at`].
pub type ItemPath = Arc<[u32]>;

/// One run pair an `assign` joined, as module-local construction nodes (`a + k` with `b + k` for
/// `k < len`), and the item that did it. When `constant` is set, `b` is the constant 0 or 1 that
/// every node of `a..a + len` was tied to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasUnion {
    pub path: ItemPath,
    pub a: u64,
    pub b: u64,
    pub len: u64,
    pub constant: bool,
}

/// A run of a signal: consecutive construction nodes, or one repeated constant bit. A signal is
/// a list of these, least significant bit first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seg {
    Nodes { first: u64, len: u64 },
    Const { value: bool, len: u64 },
}
impl Seg {
    fn len(&self) -> u64 {
        match self {
            Seg::Nodes { len, .. } | Seg::Const { len, .. } => *len,
        }
    }
    /// The part of the run from `skip` on, `len` long.
    fn part(&self, skip: u64, len: u64) -> Seg {
        match *self {
            Seg::Nodes { first, .. } => Seg::Nodes {
                first: first + skip,
                len,
            },
            Seg::Const { value, .. } => Seg::Const { value, len },
        }
    }
}
type Sig = Vec<Seg>;

/// Append a run, merging it into the last one when it continues it.
fn push_seg(sig: &mut Sig, seg: Seg) {
    if seg.len() == 0 {
        return;
    }
    match (sig.last_mut(), seg) {
        (
            Some(Seg::Nodes { first, len }),
            Seg::Nodes {
                first: next,
                len: more,
            },
        ) if *first + *len == next => *len += more,
        (
            Some(Seg::Const { value, len }),
            Seg::Const {
                value: other,
                len: more,
            },
        ) if *value == other => *len += more,
        _ => sig.push(seg),
    }
}

/// Where each cell, alias union and port of one derived module came from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Provenance {
    /// Cell name to the body item that placed it.
    pub cells: BTreeMap<String, ItemPath>,
    pub unions: Vec<AliasUnion>,
    /// Port name to its index in the header's port list (a port has no body item).
    pub ports: BTreeMap<String, usize>,
}

/// The item a path names, or `None` when the path leaves the body.
pub fn item_at<'a>(body: &'a [Item], path: &[u32]) -> Option<&'a Item> {
    let (first, mut rest) = path.split_first()?;
    let mut item = body.get(*first as usize)?;
    while !rest.is_empty() {
        let block = match &item.kind {
            ItemKind::Family { block, .. } => (rest[0] == 0).then_some(block)?,
            ItemKind::Choice {
                then, otherwise, ..
            } => match rest[0] {
                0 => then,
                1 => otherwise.as_ref()?,
                _ => return None,
            },
            ItemKind::Case { arms, .. } => &arms.get(rest[0] as usize)?.1,
            _ => return None,
        };
        let index = *rest.get(1)?;
        item = block.items.get(index as usize)?;
        rest = &rest[2..];
    }
    Some(item)
}

/// The term view of an elaborated design (RT-ARCH-814 step 3): one interned term per derived
/// module, its children by term, the parsed bodies and the provenance of everything elaborated.
#[derive(Debug)]
pub struct TermDesign {
    pub terms: TermTable,
    /// The derived module name of each term: exactly one term per derived module and the reverse.
    /// A parameterised reference met after its plain module exists would keep its overrides on
    /// the cell and give two terms one derived name; the reader hands such a design to Yosys as
    /// a whole instead (`Elab::settle`), so it never reaches this table.
    pub term_of: BTreeMap<String, TermId>,
    pub name_of: BTreeMap<TermId, String>,
    pub top: TermId,
    pub children: BTreeMap<TermId, Children>,
    /// The index in [`TermDesign::defs`] of each term's module.
    pub def_index: BTreeMap<TermId, usize>,
    pub defs: Vec<ModuleDef>,
    pub files: Vec<String>,
    /// Per derived module name.
    pub provenance: BTreeMap<String, Provenance>,
}
impl TermDesign {
    /// The view of a design whose types the term build changed (RT-ARCH-1017): the terms of the
    /// names `live` keeps, and one term for each derived name (`derived` maps it to the type it is
    /// derived from), sharing that type's module definition, children and provenance.
    pub fn with_derived(
        &self,
        derived: &BTreeMap<String, String>,
        live: &dyn Fn(&str) -> bool,
    ) -> Self {
        let mut out = TermDesign {
            terms: self.terms.clone(),
            term_of: BTreeMap::new(),
            name_of: BTreeMap::new(),
            top: self.top,
            children: self.children.clone(),
            def_index: self.def_index.clone(),
            defs: self.defs.clone(),
            files: self.files.clone(),
            provenance: self.provenance.clone(),
        };
        for (name, term) in &self.term_of {
            if live(name) {
                out.term_of.insert(name.clone(), *term);
                out.name_of.insert(*term, name.clone());
            }
        }
        for (name, base) in derived {
            if !live(name) {
                continue;
            }
            let base_term = self.term_of[base];
            let term = out.terms.derive_from(base_term);
            out.term_of.insert(name.clone(), term);
            out.name_of.insert(term, name.clone());
            out.def_index.insert(term, self.def_index[&base_term]);
            out.children.insert(term, self.children[&base_term].clone());
            if let Some(provenance) = self.provenance.get(base) {
                out.provenance.insert(name.clone(), provenance.clone());
            }
        }
        out
    }

    pub fn def_of(&self, term: TermId) -> &ModuleDef {
        &self.defs[self.def_index[&term]]
    }
}

// ---- per-derivation state -------------------------------------------------------------------

struct WireInst {
    name: String,
    width: u32,
    offset: i64,
    upto: bool,
    signed: bool,
    /// The wire's bits are the construction nodes `first..first + width`.
    first: u64,
    consts: Option<Vec<bool>>,
    /// The attributes are built from this when the module is finalized, not per generate iteration.
    origin: WireOrigin,
    dir: Option<Name>,
}

/// Where a wire came from: its source range, the kind of constant it carries (`parameter` or
/// `localparam`, empty for a declared wire) and whether it is a one-bit vector.
#[derive(Clone, Copy)]
struct WireOrigin {
    span: Span,
    kind: &'static str,
    single_bit_vector: bool,
    /// The copy of a generate index (`genblk1[3].i`), which only equality with Yosys needs.
    index_copy: bool,
}
impl WireOrigin {
    fn attributes(&self, files: &[String]) -> BTreeMap<String, Value> {
        let mut attrs = BTreeMap::new();
        if !self.kind.is_empty() {
            attrs.insert(self.kind.to_owned(), one32());
        }
        attrs.insert("src".to_owned(), Value::String(self.span.render(files)));
        if self.single_bit_vector {
            attrs.insert("single_bit_vector".to_owned(), one32());
        }
        attrs
    }
}

enum Slot {
    Const(Val),
    Wire(usize),
}
/// The innermost binding for each authored name. Leaving a generate scope
/// restores exactly the wires, local parameters and loop indices it shadowed.
#[derive(Default)]
struct GenerateScope {
    names: HashMap<Name, NameBindings>,
    frames: Vec<Vec<Name>>,
}

#[derive(Default)]
struct NameBindings {
    // A constant function reads the module constant even when a generate block shadows it.
    constant: Option<Val>,
    wire: Option<usize>,
    locals: Vec<(usize, Slot)>,
}

impl GenerateScope {
    fn push(&mut self) {
        self.frames.push(Vec::new());
    }

    fn pop(&mut self) {
        for name in self.frames.pop().expect("open generate scope") {
            self.names.get_mut(&name).expect("bound name").locals.pop();
        }
    }

    fn constant(&self, name: &str) -> Option<&Val> {
        let bindings = self.names.get(name)?;
        match bindings.locals.last() {
            Some((_, Slot::Const(v))) => Some(v),
            Some((_, Slot::Wire(_))) => None,
            None => bindings.constant.as_ref(),
        }
    }

    fn wire(&self, name: &str) -> Option<usize> {
        let bindings = self.names.get(name)?;
        match bindings.locals.last() {
            Some((_, Slot::Wire(index))) => Some(*index),
            Some((_, Slot::Const(_))) => None,
            None => bindings.wire,
        }
    }

    fn set(&mut self, name: &Name, value: Slot) {
        let depth = self.frames.len();
        let bindings = self.names.entry(name.clone()).or_default();
        if depth == 0 {
            match value {
                Slot::Const(value) => bindings.constant = Some(value),
                Slot::Wire(index) => bindings.wire = Some(index),
            }
        } else if let Some((_, slot)) = bindings.locals.last_mut().filter(|(at, _)| *at == depth) {
            *slot = value;
        } else {
            bindings.locals.push((depth, value));
            self.frames
                .last_mut()
                .expect("open generate scope")
                .push(name.clone());
        }
    }
}

struct CellInst {
    name: String,
    module: Name,
    overrides: Vec<(Name, Val)>,
    conns: Vec<(Name, Sig)>,
    src: String,
    /// The body item that placed this cell.
    path: ItemPath,
}

struct Ctx<'a> {
    scope: GenerateScope,
    fns: HashMap<Name, Arc<FnDef>>,
    memo: HashMap<(Name, Vec<Val>), Val>,
    wires: Vec<WireInst>,
    cells: Vec<CellInst>,
    joins: RangeDsu,
    constant_conflict: bool,
    files: &'a [String],
    /// Every union an `assign` made, with the item that made it.
    unions: Vec<AliasUnion>,
    /// See [`Input::omit_index_copies`].
    omit_index_copies: bool,
    /// Counters for `COMPUTWIN_STAGE_TIMING` only.
    prof: Prof,
}

/// Where interpretation goes, per item kind (gated on `COMPUTWIN_STAGE_TIMING`).
#[derive(Default)]
struct Prof {
    on: bool,
    alias_secs: f64,
    join_secs: f64,
    place_secs: f64,
    wire_secs: f64,
    local_secs: f64,
    iterations: u64,
    aliases: u64,
    places: u64,
}
impl Prof {
    fn start(&self) -> Option<std::time::Instant> {
        self.on.then(std::time::Instant::now)
    }
}

impl<'a> ScopeMut for Ctx<'a> {
    fn lookup(&self, name: &str) -> Option<Val> {
        self.lookup_ref(name).cloned()
    }
    fn lookup_ref(&self, name: &str) -> Option<&Val> {
        self.scope.constant(name)
    }
    fn function(&self, name: &str) -> Option<Arc<FnDef>> {
        self.fns.get(name).cloned()
    }
    fn memo_get(&self, key: &(Name, Vec<Val>)) -> Option<Val> {
        self.memo.get(key).cloned()
    }
    fn memo_put(&mut self, key: (Name, Vec<Val>), v: Val) {
        self.memo.insert(key, v);
    }
    fn lookup_module(&self, name: &str) -> Option<Val> {
        self.scope.names.get(name)?.constant.clone()
    }
}

impl<'a> Ctx<'a> {
    /// Tie two signals together position by position; a shorter right side is padded with zeros.
    fn join(&mut self, l: &[Seg], r: &[Seg], path: &ItemPath) {
        let (mut ri, mut roff) = (0usize, 0u64);
        for &left in l {
            let mut done = 0;
            while done < left.len() {
                let remaining = left.len() - done;
                let Some(right) = r.get(ri) else {
                    self.tie(
                        left.part(done, remaining),
                        Seg::Const {
                            value: false,
                            len: remaining,
                        },
                        path,
                    );
                    break;
                };
                let take = remaining.min(right.len() - roff);
                self.tie(left.part(done, take), right.part(roff, take), path);
                done += take;
                roff += take;
                if roff == right.len() {
                    ri += 1;
                    roff = 0;
                }
            }
        }
    }
    fn tie(&mut self, a: Seg, b: Seg, path: &ItemPath) {
        let (record, constant) = match (a, b) {
            (Seg::Nodes { first: x, len }, Seg::Nodes { first: y, .. }) => {
                self.joins.join(x, y, len);
                ((x, y), false)
            }
            (Seg::Nodes { first, len }, Seg::Const { value, .. })
            | (Seg::Const { value, .. }, Seg::Nodes { first, len }) => {
                self.joins.fix(first, len, value);
                ((first, u64::from(value)), true)
            }
            (Seg::Const { value: x, len }, Seg::Const { value: y, .. }) => {
                if x != y {
                    self.constant_conflict = true;
                }
                let _ = len;
                ((0, u64::from(y)), true)
            }
        };
        self.unions.push(AliasUnion {
            path: path.clone(),
            a: record.0,
            b: record.1,
            len: a.len(),
            constant,
        });
    }
    fn eval(&mut self, e: &Expr) -> Res<Val> {
        Evaluator::new(self).eval_self(e)
    }
    fn eval_int(&mut self, e: &Expr) -> Res<i64> {
        self.eval(e)?.as_i64()
    }

    fn decl_spec(&mut self, t: &DeclType) -> Res<(u32, bool, Option<BitRange>)> {
        Evaluator::new(self).decl_type(t, false)
    }

    /// Width, offset, upto and sign of a declared type.
    fn range_of(&mut self, t: &DeclType) -> Res<(u32, i64, bool, bool)> {
        let (w, signed, range) = self.decl_spec(t)?;
        let (offset, upto) = match range {
            Some(r) => (r.min_idx(), r.upto()),
            None => (0, false),
        };
        Ok((w, offset, upto, signed))
    }

    fn add_wire(&mut self, w: WireInst) -> usize {
        self.wires.push(w);
        self.wires.len() - 1
    }

    fn declare_wire(
        &mut self,
        full: String,
        local: &Name,
        ty: &DeclType,
        span: Span,
        dir: Option<Name>,
    ) -> Res<usize> {
        let (width, offset, upto, signed) = self.range_of(ty)?;
        let first = self.joins.allocate(u64::from(width));
        let origin = WireOrigin {
            span,
            kind: "",
            single_bit_vector: ty.range.is_some() && width == 1,
            index_copy: false,
        };
        let idx = self.add_wire(WireInst {
            name: full,
            width,
            offset,
            upto,
            signed,
            first,
            consts: None,
            origin,
            dir,
        });
        self.scope.set(local, Slot::Wire(idx));
        Ok(idx)
    }

    fn const_wire(
        &mut self,
        full: String,
        v: &Val,
        kind: &'static str,
        span: Span,
        index_copy: bool,
    ) {
        let origin = WireOrigin {
            span,
            kind,
            single_bit_vector: false,
            index_copy,
        };
        self.add_wire(WireInst {
            name: full,
            width: v.w,
            offset: 0,
            upto: false,
            signed: v.s,
            first: 0,
            consts: Some(v.bits()),
            origin,
            dir: None,
        });
    }

    /// Resize a parameter or localparam value to its declared type.
    fn typed(&mut self, ty: &DeclType, raw: Val) -> Res<Val> {
        if ty.integer {
            let mut v = raw.resize(32, true);
            v.s = true;
            v.range = None;
            return Ok(v);
        }
        if ty.range.is_some() {
            let (w, signed, range) = self.decl_spec(ty)?;
            let mut v = raw.resize(w, true);
            v.s = signed;
            v.range = range;
            return Ok(v);
        }
        let mut v = raw;
        v.range = None;
        if ty.signed {
            v.s = true;
        }
        Ok(v)
    }

    // ---- signals ---------------------------------------------------------------------------

    fn const_nodes(v: &Val) -> Sig {
        let mut sig = Sig::new();
        for i in 0..v.w {
            push_seg(
                &mut sig,
                Seg::Const {
                    value: v.bit(i),
                    len: 1,
                },
            );
        }
        sig
    }

    /// The position of the first of `lo..=hi` outside the wire, as the error says it.
    fn check_span(&self, w: &WireInst, lo: i64, hi: i64) -> Res<()> {
        let top = w.offset + w.width as i64 - 1;
        let bad = if lo < w.offset || lo > top {
            Some(lo)
        } else if hi > top {
            Some(top + 1)
        } else {
            None
        };
        match bad {
            Some(idx) => out(format!("bit select {idx} out of range of `{}`", w.name)),
            None => Ok(()),
        }
    }

    fn wire_pos(&self, w: &WireInst, idx: i64) -> Res<usize> {
        let p = if w.upto {
            w.offset + w.width as i64 - 1 - idx
        } else {
            idx - w.offset
        };
        if p < 0 || p >= w.width as i64 {
            return out(format!("bit select {idx} out of range of `{}`", w.name));
        }
        Ok(p as usize)
    }

    fn sig(&mut self, e: &Expr) -> Res<Sig> {
        match e {
            Expr::Ident(n) => {
                if let Some(i) = self.scope.wire(n) {
                    let w = &self.wires[i];
                    let mut sig = Sig::new();
                    push_seg(
                        &mut sig,
                        Seg::Nodes {
                            first: w.first,
                            len: u64::from(w.width),
                        },
                    );
                    return Ok(sig);
                }
                let v = self.eval(e)?;
                Ok(Self::const_nodes(&v))
            }
            Expr::Index(base, i) => {
                if let Expr::Ident(n) = &**base {
                    if let Some(wi) = self.scope.wire(n) {
                        let idx = self.eval_int(i)?;
                        let p = self.wire_pos(&self.wires[wi], idx)?;
                        return Ok(vec![Seg::Nodes {
                            first: self.wires[wi].first + p as u64,
                            len: 1,
                        }]);
                    }
                }
                let v = self.eval(e)?;
                Ok(Self::const_nodes(&v))
            }
            Expr::Part(base, a, b) => {
                if let Expr::Ident(n) = &**base {
                    if let Some(wi) = self.scope.wire(n) {
                        let (a, b) = (self.eval_int(a)?, self.eval_int(b)?);
                        let (lo, hi) = if self.wires[wi].upto { (a, b) } else { (b, a) };
                        if hi < lo {
                            return out("descending part select of a wire");
                        }
                        // Ascending positions, whichever way the wire is declared.
                        self.check_span(&self.wires[wi], lo, hi)?;
                        let w = &self.wires[wi];
                        let low = if w.upto {
                            w.offset + w.width as i64 - 1 - hi
                        } else {
                            lo - w.offset
                        };
                        return Ok(vec![Seg::Nodes {
                            first: w.first + low as u64,
                            len: (hi - lo + 1) as u64,
                        }]);
                    }
                }
                let v = self.eval(e)?;
                Ok(Self::const_nodes(&v))
            }
            Expr::PlusPart(base, a, w) => {
                if let Expr::Ident(n) = &**base {
                    if let Some(wi) = self.scope.wire(n) {
                        let lo = self.eval_int(a)?;
                        let width = self.eval_int(w)?;
                        let n = u32::try_from(width)
                            .ok()
                            .filter(|&n| n > 0)
                            .ok_or_else(|| {
                                EvErr::Out("non-positive indexed part-select width".into())
                            })?;
                        let hi = lo
                            .checked_add(i64::from(n) - 1)
                            .ok_or_else(|| EvErr::Out("indexed part-select overflow".into()))?;
                        self.check_span(&self.wires[wi], lo, hi)?;
                        let wire = &self.wires[wi];
                        let low = if wire.upto {
                            wire.offset + i64::from(wire.width) - 1 - hi
                        } else {
                            lo - wire.offset
                        };
                        return Ok(vec![Seg::Nodes {
                            first: wire.first + low as u64,
                            len: u64::from(n),
                        }]);
                    }
                }
                let v = self.eval(e)?;
                Ok(Self::const_nodes(&v))
            }
            Expr::Concat(parts) => {
                let mut out_sig = Sig::new();
                for p in parts.iter().rev() {
                    for seg in self.sig(p)? {
                        push_seg(&mut out_sig, seg);
                    }
                }
                Ok(out_sig)
            }
            Expr::Cond(c, a, b) => {
                let cv = self.eval(c)?;
                self.sig(if cv.is_true() { a } else { b })
            }
            _ => {
                let v = self.eval(e)?;
                Ok(Self::const_nodes(&v))
            }
        }
    }

    // ---- the body ----------------------------------------------------------------------------

    fn block_scope(&mut self, items: &[Item], prefix: std::fmt::Arguments<'_>) -> Res<()> {
        let mut counter = 0u32;
        for item in items {
            match &item.kind {
                ItemKind::Genvar(_) => {}
                ItemKind::Wire(w) => {
                    let t = self.prof.start();
                    let full = format!("{prefix}{}", w.name);
                    self.declare_wire(full, &w.name, &w.ty, w.span, None)?;
                    if let Some(t) = t {
                        self.prof.wire_secs += t.elapsed().as_secs_f64();
                    }
                }
                ItemKind::Local {
                    name,
                    ty,
                    value,
                    span,
                } => {
                    let t = self.prof.start();
                    let raw = if ty.range.is_some() || ty.integer {
                        let (w, _, _) = self.decl_spec(ty)?;
                        let mut ev = Evaluator::new(self);
                        let (sw, ss) = ev.self_type(value)?;
                        let v = ev.eval(value, sw.max(w), ss)?;
                        v.resize(w, ss)
                    } else {
                        self.eval(value)?
                    };
                    let v = self.typed(ty, raw)?;
                    self.const_wire(format!("{prefix}{name}"), &v, "localparam", *span, false);
                    self.scope.set(name, Slot::Const(v));
                    if let Some(t) = t {
                        self.prof.local_secs += t.elapsed().as_secs_f64();
                    }
                }
                ItemKind::Alias { lhs, rhs, .. } => {
                    let t = self.prof.start();
                    let l = self.sig(lhs)?;
                    let r = self.sig(rhs)?;
                    let t_join = self.prof.start();
                    self.join(&l, &r, &item.path);
                    if let Some(t) = t_join {
                        self.prof.join_secs += t.elapsed().as_secs_f64();
                    }
                    if let Some(t) = t {
                        self.prof.alias_secs += t.elapsed().as_secs_f64();
                        self.prof.aliases += 1;
                    }
                }
                ItemKind::Place(p) => {
                    let t = self.prof.start();
                    if self.scope.wire(&p.name).is_some() {
                        return out(format!(
                            "cell `{}` is named like a visible wire (Yosys makes an interface dummy wire)",
                            p.name
                        ));
                    }
                    let mut overrides = Vec::new();
                    for (n, e) in &p.bindings {
                        overrides.push((n.clone(), self.eval(e)?));
                    }
                    let mut conns = Vec::new();
                    for (n, e) in &p.conns {
                        let bits = match e {
                            Some(e) => self.sig(e)?,
                            None => Sig::new(),
                        };
                        conns.push((n.clone(), bits));
                    }
                    self.cells.push(CellInst {
                        name: format!("{prefix}{}", p.name),
                        module: p.module.clone(),
                        overrides,
                        conns,
                        src: p.span.render(self.files),
                        path: item.path.clone(),
                    });
                    if let Some(t) = t {
                        self.prof.place_secs += t.elapsed().as_secs_f64();
                        self.prof.places += 1;
                    }
                }
                ItemKind::Family {
                    index,
                    init,
                    cond,
                    step,
                    block,
                    span,
                } => {
                    counter += 1;
                    let label = match &block.name {
                        Some(n) => n.to_string(),
                        None => format!("genblk{counter}"),
                    };
                    self.scope.push();
                    let mut i = self.eval(init)?.resize(32, true);
                    i.s = true;
                    let mut guard = 0u64;
                    loop {
                        self.scope.set(index, Slot::Const(i.clone()));
                        if !self.eval(cond)?.is_true() {
                            break;
                        }
                        guard += 1;
                        self.prof.iterations += 1;
                        if guard > 20_000_000 {
                            return out("generate loop does not terminate");
                        }
                        let n = i.as_i64()?;
                        if !self.omit_index_copies {
                            self.const_wire(
                                format!("{prefix}{label}[{n}].{index}"),
                                &i,
                                "localparam",
                                *span,
                                true,
                            );
                        }
                        self.scope.push();
                        let r =
                            self.block_scope(&block.items, format_args!("{prefix}{label}[{n}]."));
                        self.scope.pop();
                        r?;
                        let mut next = self.eval(step)?.resize(32, true);
                        next.s = true;
                        i = next;
                    }
                    self.scope.pop();
                }
                ItemKind::Choice {
                    cond,
                    then,
                    otherwise,
                    ..
                } => {
                    counter += 1;
                    let truth = self.eval(cond)?.is_true();
                    let taken = if truth {
                        Some(then)
                    } else {
                        otherwise.as_ref()
                    };
                    if let Some(b) = taken {
                        self.enter_block(b, prefix, counter)?;
                    }
                }
                ItemKind::Case { sel, arms, .. } => {
                    counter += 1;
                    let mut chosen: Option<&Block> = None;
                    'arms: for (labels, block) in arms {
                        if let Some(labels) = labels {
                            for l in labels {
                                let eq = Expr::Binary(
                                    BinOp::Eq,
                                    Box::new(sel.clone()),
                                    Box::new(l.clone()),
                                );
                                if self.eval(&eq)?.is_true() {
                                    chosen = Some(block);
                                    break 'arms;
                                }
                            }
                        }
                    }
                    if chosen.is_none() {
                        chosen = arms
                            .iter()
                            .find(|(labels, _)| labels.is_none())
                            .map(|(_, b)| b);
                    }
                    if let Some(b) = chosen {
                        self.enter_block(b, prefix, counter)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Evaluate the chosen block of a `Choice` or `Case`.
    fn enter_block(&mut self, b: &Block, prefix: std::fmt::Arguments<'_>, counter: u32) -> Res<()> {
        let label = match &b.name {
            Some(n) => n.to_string(),
            None => format!("genblk{counter}"),
        };
        self.scope.push();
        let r = self.block_scope(&b.items, format_args!("{prefix}{label}."));
        self.scope.pop();
        r
    }
}

// ---- the design --------------------------------------------------------------------------------

/// One cell of a derived module and what it resolves to.
struct RawCell {
    inst: CellInst,
    /// Overrides in the child's parameter declaration order.
    ordered: Vec<(Name, Val)>,
    /// Directions of the connected child ports.
    dirs: Vec<(Name, String)>,
    /// The module type once resolved, as Yosys's `hierarchy` settles it.
    ty: Option<String>,
    /// Yosys derived this cell's module from a plain module that already existed (a parameterised
    /// reference met after its plain module was made): such a cell does not get
    /// `module_not_derived`.
    from_existing: bool,
}

/// A derived module before bit numbering.
struct RawModule {
    def: Name,
    /// The explicit overrides, in the module's parameter declaration order.
    overrides: Vec<(Name, Val)>,
    wires: Vec<WireInst>,
    cells: Vec<RawCell>,
    joins: RangeDsu,
    constant_conflict: bool,
    unions: Vec<AliasUnion>,
    attrs: BTreeMap<String, Value>,
    pdv: BTreeMap<String, Value>,
}

struct Elab<'a> {
    defs: HashMap<Name, &'a ModuleDef>,
    files: &'a [String],
    terms: TermTable,
    created: BTreeMap<String, RawModule>,
    /// Yosys visits modules in the order their identifiers were first made (`IdString` order,
    /// which is not the byte order of the names): a plain module's identifier is made when the
    /// first cell naming it is generated, a derived module's when it is derived.
    ids: HashMap<String, u64>,
    max_depth: usize,
    omit_index_copies: bool,
    census: Census,
}

enum Fail {
    Out(String),
    Design(anyhow::Error),
}
impl From<EvErr> for Fail {
    fn from(e: EvErr) -> Self {
        let EvErr::Out(s) = e;
        Fail::Out(s)
    }
}

impl<'a> Elab<'a> {
    /// Overrides in the module's parameter declaration order.
    fn order_overrides(
        def: &ModuleDef,
        overrides: &[(Name, Val)],
    ) -> Result<Vec<(Name, Val)>, Fail> {
        let mut ordered = Vec::new();
        for pd in &def.params {
            if let Some((n, v)) = overrides.iter().find(|(n, _)| *n == pd.name) {
                ordered.push((n.clone(), v.clone()));
            }
        }
        if ordered.len() != overrides.len() {
            return Err(Fail::Out(format!(
                "an override of a parameter `{}` does not declare",
                def.name
            )));
        }
        Ok(ordered)
    }

    /// Create a module from its abstract form with these overrides (Yosys's `derive`).
    fn create(
        &mut self,
        module: &Name,
        overrides: &[(Name, Val)],
        top: bool,
    ) -> Result<String, Fail> {
        let def: &ModuleDef = self
            .defs
            .get(module)
            .copied()
            .ok_or_else(|| Fail::Out(format!("undefined module `{module}`")))?;
        let ordered = Self::order_overrides(def, overrides)?;
        let name = if top {
            module.to_string()
        } else {
            derived_name(module, &ordered)
        };
        if self.created.contains_key(&name) {
            return Ok(name);
        }
        if self.created.len() > 2_000_000 {
            return Err(Fail::Out("too many derived modules".into()));
        }
        // A fallback names the module whose construct caused it.
        let build_started = std::time::Instant::now();
        let built = self.build(def, &ordered, top);
        self.census.build_secs += build_started.elapsed().as_secs_f64();
        let raw = built.map_err(|fail| match fail {
            Fail::Out(why) if !why.starts_with("module ") => {
                Fail::Out(format!("module {module}: {why}"))
            }
            other => other,
        })?;
        self.touch(&name);
        for c in &raw.cells {
            self.touch(&c.inst.module);
        }
        self.created.insert(name.clone(), raw);
        Ok(name)
    }

    /// Note the first making of an identifier.
    fn touch(&mut self, name: &str) {
        let next = self.ids.len() as u64;
        self.ids.entry(name.to_owned()).or_insert(next);
    }

    /// Yosys's `hierarchy` settles cell types in passes: each pass walks the modules reachable
    /// through settled cells in name order, and each module's cells in reverse creation order. A
    /// cell whose module already exists (plain or derived) takes it as is; otherwise the abstract
    /// module is derived for the cell's overrides. A parameterised reference met after the plain
    /// module exists is derived from it and does not get `module_not_derived`; for a blackbox it
    /// keeps its overrides on the cell instead, which the reader does not reproduce. Modules
    /// are visited in the order their identifiers were first made, which `ids` follows.
    fn settle(&mut self, top: &str) -> Result<(), Fail> {
        for _pass in 0..=self.max_depth + 2 {
            let mut used: Vec<String> = self.used(top)?.into_iter().collect();
            used.sort_by_key(|name| self.ids.get(name).copied().unwrap_or(u64::MAX));
            let mut did = false;
            for name in &used {
                let count = self.created[name].cells.len();
                for i in (0..count).rev() {
                    if self.created[name].cells[i].ty.is_some() {
                        continue;
                    }
                    let (module, ordered, cell_name) = {
                        let c = &self.created[name].cells[i];
                        (
                            c.inst.module.clone(),
                            c.ordered.clone(),
                            c.inst.name.clone(),
                        )
                    };
                    let Some(def) = self.defs.get(&module).copied() else {
                        let parent_def = self.defs[&self.created[name].def];
                        return Err(Fail::Design(missing_module(
                            &module, name, &cell_name, parent_def, self.files,
                        )));
                    };
                    let existing = self.created.contains_key(&*module);
                    if existing && !ordered.is_empty() && def.blackbox {
                        // Yosys leaves a blackbox cell's overrides on the cell and takes the plain
                        // module's specification, which the reader does not reproduce.
                        return Err(Fail::Out(format!(
                            "`{module}` is referenced with parameter overrides after its plain module exists"
                        )));
                    }
                    let ty = if existing && ordered.is_empty() {
                        module.to_string()
                    } else {
                        self.create(&def.name.clone(), &ordered, false)?
                    };
                    // Yosys derives a parameterised reference from the existing plain module
                    // without marking the cell `module_not_derived`.
                    self.created.get_mut(name).unwrap().cells[i].from_existing =
                        existing && !ordered.is_empty();
                    self.created.get_mut(name).unwrap().cells[i].ty = Some(ty);
                    did = true;
                }
            }
            if !did {
                return Ok(());
            }
        }
        Err(Fail::Out(
            "hierarchy does not settle within the depth budget".into(),
        ))
    }

    /// Modules reachable from the top through settled cells, sorted by name.
    fn used(&self, top: &str) -> Result<BTreeSet<String>, Fail> {
        let mut used = BTreeSet::new();
        let mut stack = vec![(top.to_owned(), false)];
        let mut path: Vec<String> = Vec::new();
        while let Some((name, leaving)) = stack.pop() {
            if leaving {
                path.pop();
                continue;
            }
            if path.contains(&name) {
                return Err(Fail::Out("recursive hierarchy".into()));
            }
            if !used.insert(name.clone()) {
                continue;
            }
            path.push(name.clone());
            stack.push((name.clone(), true));
            for c in &self.created[&name].cells {
                if let Some(ty) = &c.ty {
                    stack.push((ty.clone(), false));
                }
            }
        }
        Ok(used)
    }

    /// Evaluate one derivation.
    fn build(
        &mut self,
        def: &'a ModuleDef,
        overrides: &[(Name, Val)],
        top: bool,
    ) -> Result<RawModule, Fail> {
        let mut ctx = Ctx {
            scope: GenerateScope::default(),
            fns: def
                .functions
                .iter()
                .map(|f| (f.name.clone(), f.clone()))
                .collect(),
            memo: HashMap::new(),
            wires: Vec::new(),
            cells: Vec::new(),
            // Construction nodes 0 and 1 are reserved for the constants.
            joins: RangeDsu::new(2),
            constant_conflict: false,
            files: self.files,
            unions: Vec::new(),
            omit_index_copies: self.omit_index_copies,
            prof: Prof {
                on: fabric_model::stage_timing::enabled(),
                ..Prof::default()
            },
        };
        let mut pdv: BTreeMap<String, Value> = BTreeMap::new();
        for pd in &def.params {
            let raw = match overrides.iter().find(|(n, _)| *n == pd.name) {
                Some((_, v)) => v.clone(),
                None => ctx.eval(&pd.default)?,
            };
            let v = ctx.typed(&pd.ty, raw)?;
            pdv.insert(pd.name.to_string(), param_json(&v));
            ctx.const_wire(pd.name.to_string(), &v, "parameter", pd.span, false);
            ctx.scope.set(&pd.name, Slot::Const(v));
        }
        for p in &def.ports {
            ctx.declare_wire(
                p.name.to_string(),
                &p.name,
                &p.ty,
                p.span,
                Some(p.dir.clone()),
            )?;
        }
        if !def.blackbox {
            ctx.block_scope(&def.body, format_args!(""))?;
            // The finalized cell table is keyed by name. Reject collisions before
            // that table can overwrite either of the authored cells.
            let mut origins = HashMap::with_capacity(ctx.cells.len());
            for cell in &ctx.cells {
                if let Some(first) = origins.insert(cell.name.as_str(), cell.src.as_str()) {
                    let (path, span) = cell.src.rsplit_once(':').expect("rendered source span");
                    let (line, _) = span
                        .split_once('.')
                        .expect("rendered source line and column");
                    return Err(Fail::Design(YosysFailure {
                        label: "elaborate".into(),
                        log: format!(
                            "{path}:{line}: ERROR:Cannot add cell `\\{}' because a cell with the same name was already created at {first}!\n",
                            cell.name
                        ),
                    }.into()));
                }
            }
        }
        self.census.unions += ctx.unions.len() as u64;
        self.census.prof.alias_secs += ctx.prof.alias_secs;
        self.census.prof.join_secs += ctx.prof.join_secs;
        self.census.prof.place_secs += ctx.prof.place_secs;
        self.census.prof.wire_secs += ctx.prof.wire_secs;
        self.census.prof.local_secs += ctx.prof.local_secs;
        self.census.prof.iterations += ctx.prof.iterations;
        self.census.prof.aliases += ctx.prof.aliases;
        self.census.prof.places += ctx.prof.places;
        let mut attrs = BTreeMap::new();
        attrs.insert("hdlname".to_owned(), Value::String(def.name.to_string()));
        attrs.insert("src".to_owned(), Value::String(def.span.render(self.files)));
        if top {
            attrs.insert("top".to_owned(), one32());
        }
        if def.blackbox {
            attrs.insert("blackbox".to_owned(), one32());
        }
        // Yosys marks a module `dynports` when a wire declared at module level (a port or not)
        // has a range that names an identifier.
        let ranged = |t: &DeclType| {
            t.range
                .as_ref()
                .is_some_and(|r| has_ident(&r.msb) || has_ident(&r.lsb))
        };
        let dynamic = def.ports.iter().any(|p| ranged(&p.ty))
            || def
                .body
                .iter()
                .any(|i| matches!(&i.kind, ItemKind::Wire(w) if ranged(&w.ty)));
        if dynamic {
            attrs.insert("dynports".to_owned(), one32());
        }
        for a in &def.attrs {
            if &*a.name == "rt_spec" {
                let Some(e) = &a.value else {
                    return Err(Fail::Out("rt_spec without a value".into()));
                };
                let v = ctx.eval(e)?;
                attrs.insert("rt_spec".to_owned(), param_json(&v));
            }
        }
        let mut cells = Vec::new();
        for c in std::mem::take(&mut ctx.cells) {
            // A module that is defined nowhere is reported when its cell settles.
            let mut ordered = Vec::new();
            let mut dirs = Vec::new();
            if let Some(child_def) = self.defs.get(&c.module) {
                ordered = Self::order_overrides(child_def, &c.overrides).map_err(|_| {
                    Fail::Out(format!(
                        "`{}` overrides a parameter `{}` does not declare",
                        c.name, c.module
                    ))
                })?;
                for (port, _) in &c.conns {
                    match child_def.ports.iter().find(|p| p.name == *port) {
                        Some(p) => dirs.push((port.clone(), p.dir.to_string())),
                        None => {
                            return Err(Fail::Out(format!(
                                "cell `{}` connects unknown port `{port}` of `{}`",
                                c.name, c.module
                            )))
                        }
                    }
                }
            }
            cells.push(RawCell {
                inst: c,
                ordered,
                dirs,
                ty: None,
                from_existing: false,
            });
        }
        Ok(RawModule {
            def: def.name.clone(),
            overrides: overrides.to_vec(),
            wires: std::mem::take(&mut ctx.wires),
            cells,
            joins: ctx.joins,
            constant_conflict: ctx.constant_conflict,
            unions: std::mem::take(&mut ctx.unions),
            attrs,
            pdv,
        })
    }

    /// The modules reachable from the top with their `Children`, as the final design.
    #[allow(clippy::type_complexity)]
    fn finish(&mut self, top: &str) -> Result<Finished, Fail> {
        let used = self.used(top)?;
        let mut modules = BTreeMap::new();
        let mut all_children = BTreeMap::new();
        let mut term_of = BTreeMap::new();
        let mut children_by_term = BTreeMap::new();
        let mut provenance = BTreeMap::new();
        for name in &used {
            let mut raw = self
                .created
                .remove(name)
                .expect("a used module was created");
            let own = self.terms.intern(term_for(&raw.def, &raw.overrides));
            term_of.insert(name.clone(), own);
            let mut agg: BTreeMap<(String, TermId), u64> = BTreeMap::new();
            for c in &raw.cells {
                let id = self.terms.intern(term_for(&c.inst.module, &c.ordered));
                *agg.entry((pattern_of(&c.inst.name), id)).or_insert(0) += 1;
            }
            let children = Children {
                families: agg
                    .into_iter()
                    .map(|((pattern, child), multiplicity)| ChildFamily {
                        pattern,
                        child,
                        multiplicity,
                    })
                    .collect(),
            };
            let def = self.defs[&raw.def];
            provenance.insert(
                name.clone(),
                Provenance {
                    cells: raw
                        .cells
                        .iter()
                        .map(|c| (c.inst.name.clone(), c.inst.path.clone()))
                        .collect(),
                    unions: std::mem::take(&mut raw.unions),
                    ports: def
                        .ports
                        .iter()
                        .enumerate()
                        .map(|(i, p)| (p.name.to_string(), i))
                        .collect(),
                },
            );
            modules.insert(
                name.clone(),
                Self::finalize(raw, self.files, &mut self.census),
            );
            children_by_term.insert(own, children.clone());
            all_children.insert(name.clone(), children);
        }
        Ok(Finished {
            modules,
            children: all_children,
            term_of,
            children_by_term,
            provenance,
        })
    }

    fn finalize(mut raw: RawModule, files: &[String], census: &mut Census) -> Module {
        let finalize_started = std::time::Instant::now();
        census.modules += 1;
        let resolved = raw.joins.resolve();
        // Tying the two constants together makes every constant read as 0, as one union-find
        // class of both would.
        let conflict = raw.constant_conflict || resolved.conflicts();
        let constant = |value: bool| Run::Constant {
            value: if value && !conflict { "1" } else { "0" }.into(),
            len: 1,
        };
        // Numbering is assigned later by `canonical_bits`; here a node's class is its
        // representative range. Each signal is written run by run, never bit by bit.
        let bits_of = |sig: &[Seg]| -> Bits {
            let mut bits = Bits::new();
            for seg in sig {
                match *seg {
                    Seg::Const { value, len } => {
                        let mut run = constant(value);
                        if let Run::Constant { len: l, .. } = &mut run {
                            *l = len as u32;
                        }
                        bits.push_run(run);
                    }
                    Seg::Nodes { first, len } => {
                        let mut at = first;
                        let end = first + len;
                        while at < end {
                            let (class, offset) = resolved.class_of(at);
                            let piece = (resolved.width(class) - offset).min(end - at);
                            if resolved.is_fixed(class) {
                                let value = resolved.constant(class).unwrap_or(false);
                                let mut run = constant(value);
                                if let Run::Constant { len: l, .. } = &mut run {
                                    *l = piece as u32;
                                }
                                bits.push_run(run);
                            } else {
                                bits.push_run(Run::Wires {
                                    first: resolved.representative(class) + offset,
                                    len: piece as u32,
                                });
                            }
                            at += piece;
                        }
                    }
                }
            }
            bits
        };
        let mut ports = BTreeMap::new();
        let mut netnames = BTreeMap::new();
        for w in std::mem::take(&mut raw.wires) {
            let bits_started = std::time::Instant::now();
            let bits: Bits = match &w.consts {
                Some(c) => c
                    .iter()
                    .map(|b| Bit::Constant(if *b { "1" } else { "0" }.into()))
                    .collect(),
                None => bits_of(&[Seg::Nodes {
                    first: w.first,
                    len: u64::from(w.width),
                }]),
            };
            census.bits_secs += bits_started.elapsed().as_secs_f64();
            census.runs += bits.runs().len() as u64;
            census.name_bytes += w.name.len() as u64;
            if w.dir.is_some() {
                census.ports += 1;
            } else if w.origin.index_copy {
                census.index_copies += 1;
            } else if w.origin.kind == "localparam" {
                census.localparams += 1;
            } else if w.origin.kind == "parameter" {
                census.parameters += 1;
            } else {
                census.declared += 1;
            }
            if let Some(dir) = &w.dir {
                ports.insert(
                    w.name.clone(),
                    Port {
                        direction: dir.to_string(),
                        bits: bits.clone(),
                        offset: w.offset,
                        upto: u8::from(w.upto),
                    },
                );
            }
            let attrs_started = std::time::Instant::now();
            let attributes = w.origin.attributes(files);
            census.attrs_secs += attrs_started.elapsed().as_secs_f64();
            census.src_bytes += attributes
                .get("src")
                .and_then(Value::as_str)
                .map_or(0, |s| s.len() as u64);
            netnames.insert(
                w.name,
                Net {
                    bits,
                    attributes,
                    offset: w.offset,
                    upto: u8::from(w.upto),
                    signed: u8::from(w.signed),
                },
            );
        }
        let mut cells = BTreeMap::new();
        for c in std::mem::take(&mut raw.cells) {
            census.cells += 1;
            census.cell_src_bytes += c.inst.src.len() as u64;
            let mut attributes = BTreeMap::new();
            if !c.from_existing {
                attributes.insert("module_not_derived".to_owned(), one32());
            }
            attributes.insert("src".to_owned(), Value::String(c.inst.src));
            let mut connections = BTreeMap::new();
            for (p, bits) in &c.inst.conns {
                connections.insert(p.to_string(), bits_of(bits));
            }
            cells.insert(
                c.inst.name,
                Cell {
                    module_type: c.ty.unwrap_or_default(),
                    parameters: BTreeMap::new(),
                    attributes,
                    connections,
                    port_directions: c
                        .dirs
                        .iter()
                        .map(|(p, d)| (p.to_string(), d.clone()))
                        .collect(),
                },
            );
        }
        census.finalize_secs += finalize_started.elapsed().as_secs_f64();
        Module {
            typed_parameters: BTreeMap::new(),
            attributes: raw.attrs,
            parameter_default_values: raw.pdv,
            ports,
            cells,
            netnames,
        }
    }
}

/// What the reader wrote, counted for `COMPUTWIN_STAGE_TIMING` (RT-ARCH-814 4b.3e).
#[derive(Default)]
struct Census {
    build_secs: f64,
    finalize_secs: f64,
    bits_secs: f64,
    attrs_secs: f64,
    ports: u64,
    declared: u64,
    parameters: u64,
    localparams: u64,
    index_copies: u64,
    runs: u64,
    src_bytes: u64,
    name_bytes: u64,
    cells: u64,
    cell_src_bytes: u64,
    modules: u64,
    unions: u64,
    prof: Prof,
}
impl Census {
    fn report(&self) {
        if !fabric_model::stage_timing::enabled() {
            return;
        }
        eprintln!(
            "native_census_build iterations={} aliases={} places={} unions={} alias_secs={:.3} of_which_join_secs={:.3} place_secs={:.3} wire_secs={:.3} local_secs={:.3}",
            self.prof.iterations,
            self.prof.aliases,
            self.prof.places,
            self.unions,
            self.prof.alias_secs,
            self.prof.join_secs,
            self.prof.place_secs,
            self.prof.wire_secs,
            self.prof.local_secs
        );
        eprintln!(
            "native_census build_secs={:.3} finalize_secs={:.3} finalize_bits_secs={:.3} finalize_attrs_secs={:.3} modules={} net_names={} ports={} declared_wires={} parameters={} localparams={} index_copies={} runs={} net_src_bytes={} net_name_bytes={} cells={} cell_src_bytes={}",
            self.build_secs,
            self.finalize_secs,
            self.bits_secs,
            self.attrs_secs,
            self.modules,
            self.ports + self.declared + self.parameters + self.localparams + self.index_copies,
            self.ports,
            self.declared,
            self.parameters,
            self.localparams,
            self.index_copies,
            self.runs,
            self.src_bytes,
            self.name_bytes,
            self.cells,
            self.cell_src_bytes,
        );
    }
}

struct Finished {
    modules: BTreeMap<String, Module>,
    children: BTreeMap<String, Children>,
    term_of: BTreeMap<String, TermId>,
    children_by_term: BTreeMap<TermId, Children>,
    provenance: BTreeMap<String, Provenance>,
}

/// The term of a module applied to explicit overrides in declaration order.
fn term_for(module: &Name, ordered: &[(Name, Val)]) -> Term {
    Term {
        module: module.clone(),
        bindings: ordered
            .iter()
            .map(|(n, v)| {
                (
                    n.clone(),
                    BoundValue {
                        width: v.w,
                        signed: v.s,
                        string: v.st,
                        bits: v.bits(),
                    },
                )
            })
            .collect(),
    }
}

/// Whether an expression names an identifier (a call's own name does not count).
fn has_ident(e: &Expr) -> bool {
    match e {
        Expr::Num(_) | Expr::Str(_) => false,
        Expr::Ident(_) => true,
        Expr::Index(a, b) | Expr::Binary(_, a, b) => has_ident(a) || has_ident(b),
        Expr::Part(a, b, c) | Expr::PlusPart(a, b, c) | Expr::Cond(a, b, c) => {
            has_ident(a) || has_ident(b) || has_ident(c)
        }
        Expr::Concat(v) => v.iter().any(has_ident),
        Expr::Unary(_, a) => has_ident(a),
        Expr::Call(_, args) => args.iter().any(has_ident),
    }
}

/// A cell's path with indices removed: `lp[3].genblk1[2].c` becomes `lp[].genblk1[].c`.
fn pattern_of(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '[' {
            while let Some(&d) = chars.peek() {
                if d == ']' {
                    break;
                }
                chars.next();
            }
        }
    }
    out
}

fn param_json(v: &Val) -> Value {
    if v.st {
        let t = v.text();
        // Yosys writes a string made only of 0/1/x/z (an empty one too) with a trailing space.
        let ambiguous = t.chars().all(|c| matches!(c, '0' | '1' | 'x' | 'z'));
        Value::String(if ambiguous { format!("{t} ") } else { t })
    } else {
        Value::String(bit_string(v))
    }
}

/// The error Yosys prints for a module instantiated and defined nowhere, with the AST lines the
/// consumers parse for its location.
fn missing_module(
    module: &str,
    parent: &str,
    cell: &str,
    parent_def: &ModuleDef,
    files: &[String],
) -> anyhow::Error {
    // Internal names (`$paramod...`) print without the public-name backslash.
    let shown = if parent.starts_with('$') {
        parent.to_owned()
    } else {
        format!("\\{parent}")
    };
    let mut log = format!(
        "ERROR: Module `\\{module}' referenced in module `{shown}' in cell `\\{cell}' is not part of the design.\n"
    );
    log.push_str(&format!(
        "AST_MODULE <{}> str='$abstract\\{}'\n",
        parent_def.span.render(files),
        parent_def.name
    ));
    fn cells(items: &[Item], files: &[String], log: &mut String) {
        for it in items {
            match &it.kind {
                ItemKind::Place(p) => log.push_str(&format!(
                    "  AST_CELL <{}> str='\\{}'\n",
                    p.span.render(files),
                    p.name
                )),
                ItemKind::Family { block, .. } => cells(&block.items, files, log),
                ItemKind::Choice {
                    then, otherwise, ..
                } => {
                    cells(&then.items, files, log);
                    if let Some(o) = otherwise {
                        cells(&o.items, files, log);
                    }
                }
                ItemKind::Case { arms, .. } => {
                    for (_, b) in arms {
                        cells(&b.items, files, log);
                    }
                }
                _ => {}
            }
        }
    }
    cells(&parent_def.body, files, &mut log);
    anyhow::Error::new(YosysFailure {
        label: "elaborate".into(),
        log,
    })
}

// ---- declarations ------------------------------------------------------------------------------

fn declared_cells(
    items: &[Item],
    files: &[String],
    scopes: &mut Vec<GenerateDeclaration>,
    out: &mut Vec<CellDeclaration>,
) {
    for it in items {
        match &it.kind {
            ItemKind::Place(p) => out.push(CellDeclaration {
                name: p.name.to_string(),
                source: p.span.render(files),
                scopes: scopes.clone(),
            }),
            ItemKind::Family { block, .. } => {
                scopes.push(GenerateDeclaration {
                    name: block.name.as_deref().unwrap_or("").to_owned(),
                    indexed: true,
                });
                declared_cells(&block.items, files, scopes, out);
                scopes.pop();
            }
            ItemKind::Choice {
                then, otherwise, ..
            } => {
                for b in std::iter::once(then).chain(otherwise.iter()) {
                    scopes.push(GenerateDeclaration {
                        name: b.name.as_deref().unwrap_or("").to_owned(),
                        indexed: false,
                    });
                    declared_cells(&b.items, files, scopes, out);
                    scopes.pop();
                }
            }
            ItemKind::Case { arms, .. } => {
                for (_, b) in arms {
                    scopes.push(GenerateDeclaration {
                        name: b.name.as_deref().unwrap_or("").to_owned(),
                        indexed: false,
                    });
                    declared_cells(&b.items, files, scopes, out);
                    scopes.pop();
                }
            }
            _ => {}
        }
    }
}

// ---- canonical bit numbering ---------------------------------------------------------------------

/// Renumber every wire bit of the modules by first use over ports, cells (connections in port
/// name order) and netnames, each in name order. Two elaborations with the same net partition
/// per module have the same canonical form, whatever numbers their tools chose.
pub fn canonical_bits(modules: &mut BTreeMap<String, Module>) {
    for m in modules.values_mut() {
        let mut numbering = Numbering::default();
        for p in m.ports.values_mut() {
            p.bits = numbering.renumber(&p.bits);
        }
        for c in m.cells.values_mut() {
            for bits in c.connections.values_mut() {
                *bits = numbering.renumber(bits);
            }
        }
        for n in m.netnames.values_mut() {
            n.bits = numbering.renumber(&n.bits);
        }
    }
}

/// First-use numbering over runs: an interval map from old wire ranges to new ones. A run that
/// was partly seen is split at the seen part; the unseen parts take the next numbers in order.
#[derive(Default)]
struct Numbering {
    /// Old start to (length, new start); the intervals are disjoint.
    seen: BTreeMap<u64, (u64, u64)>,
    count: u64,
}
impl Numbering {
    fn renumber(&mut self, bits: &Bits) -> Bits {
        let mut out = Bits::new();
        for run in bits.runs() {
            let Run::Wires { first, len } = run else {
                out.push_run(run.clone());
                continue;
            };
            let (mut at, end) = (*first, *first + u64::from(*len));
            while at < end {
                let known = self
                    .seen
                    .range(..=at)
                    .next_back()
                    .filter(|(start, (l, _))| at < **start + l)
                    .map(|(start, (l, new))| (*start, *l, *new));
                let (piece, new) = match known {
                    Some((start, l, new)) => {
                        let piece = (start + l).min(end) - at;
                        (piece, new + (at - start))
                    }
                    None => {
                        let gap_end = self
                            .seen
                            .range(at..)
                            .next()
                            .map_or(end, |(start, _)| (*start).min(end));
                        let piece = gap_end - at;
                        let new = self.count + 2;
                        self.count += piece;
                        self.seen.insert(at, (piece, new));
                        (piece, new)
                    }
                };
                out.push_run(Run::Wires {
                    first: new,
                    len: piece as u32,
                });
                at += piece;
            }
        }
        out
    }
}

/// Today's per-bit algorithm, kept as the oracle of [`canonical_bits`]: the law test compares
/// the two on every corpus module.
#[doc(hidden)]
pub fn canonical_bits_per_bit(modules: &mut BTreeMap<String, Module>) {
    for m in modules.values_mut() {
        let mut map: HashMap<u64, u64> = HashMap::new();
        let mut renum = |bits: &Bits| -> Bits {
            bits.iter()
                .map(|b| match b {
                    Bit::Wire(w) => {
                        let next = map.len() as u64 + 2;
                        Bit::Wire(*map.entry(w).or_insert(next))
                    }
                    c => c,
                })
                .collect()
        };
        for p in m.ports.values_mut() {
            p.bits = renum(&p.bits);
        }
        for c in m.cells.values_mut() {
            for bits in c.connections.values_mut() {
                *bits = renum(bits);
            }
        }
        for n in m.netnames.values_mut() {
            n.bits = renum(&n.bits);
        }
    }
}

// ---- entry point ---------------------------------------------------------------------------------

/// Inputs of one native elaboration.
pub struct Input<'a> {
    pub project: &'a Project,
    pub parameters: &'a BTreeMap<String, ParameterValue>,
    /// Sources in the order Yosys reads them (authored, then library modules).
    pub sources: &'a [PathBuf],
    /// (directory to read, directory name shown in `src`).
    pub include_dirs: Vec<(PathBuf, PathBuf)>,
    pub max_depth: usize,
    /// Leave out the copies of a generate index (RT-ARCH-814 4b.3e): the shape the term track
    /// reads. Off, the module equals what Yosys writes.
    pub omit_index_copies: bool,
}

pub fn elaborate(input: &Input) -> Outcome {
    let started = std::time::Instant::now();
    let mut pre = Pre::new(input.include_dirs.clone());
    for (name, value) in &input.project.manifest.defines {
        pre.defines.insert(name.clone(), value.to_string());
    }
    let mut parsed = Parsed {
        modules: vec![],
        diags: vec![],
    };
    let mut seen = BTreeSet::new();
    let mut all_tokens = Vec::new();
    let (mut lex_secs, mut parse_only_secs) = (0.0_f64, 0.0_f64);
    for src in input.sources {
        let lex_started = std::time::Instant::now();
        let toks = match pre.lex_file(src) {
            Ok(t) => t,
            Err(e) => return Outcome::Fallback(format!("preprocessor: {e}")),
        };
        lex_secs += lex_started.elapsed().as_secs_f64();
        let parse_started = std::time::Instant::now();
        parse_file(&toks, &mut parsed, &mut seen);
        parse_only_secs += parse_started.elapsed().as_secs_f64();
        all_tokens.push(toks);
    }
    let files = pre.files.clone();
    // A syntax error is Yosys's to report.
    if let Some(m) = parsed.modules.iter().find(|m| {
        m.outside_subset
            .as_ref()
            .is_some_and(|r| r.starts_with("syntax"))
    }) {
        return Outcome::Fallback(format!(
            "module {}: {}",
            m.name,
            m.outside_subset.clone().unwrap_or_default()
        ));
    }
    // Yosys's parser rejects a redefinition while reading, before any AST-level finding.
    // Yosys replaces an existing blackbox module instead (and its AST dump then names both
    // declarations, reported with the declarations below).
    let redefines_a_box = |module: &str| {
        parsed
            .modules
            .iter()
            .find(|m| &*m.name == module)
            .is_some_and(|m| m.blackbox)
    };
    if let Some(Diag::Duplicate { module, span }) = parsed
        .diags
        .iter()
        .find(|d| matches!(d, Diag::Duplicate { module, .. } if !redefines_a_box(module)))
    {
        return Outcome::Failed(crate::elaborate::source_diagnostic(
            input.project,
            input.sources,
            &files[span.file as usize],
            span.l1,
            &format!("Re-definition of module `$abstract\\{module}'!"),
        ));
    }
    if let Some(d) = parsed
        .diags
        .iter()
        .find(|d| !matches!(d, Diag::Duplicate { .. }))
    {
        let msg = match d {
            Diag::UnknownAttribute {
                attribute,
                module,
                span,
            } => format!(
                "unknown physical attribute {attribute} in source module {module} at {}",
                span.render(&files)
            ),
            Diag::Behavioral { kind, span } => format!(
                "unsupported behavioral construct {kind} at {}",
                span.render(&files)
            ),
            Diag::Duplicate { .. } => unreachable!("handled above"),
        };
        return Outcome::Failed(anyhow!(msg));
    }
    // `assign #delay` first (anywhere), then `specify`.
    for toks in &all_tokens {
        for (i, t) in toks.iter().enumerate() {
            if t.kind == TK::Ident && t.text == "assign" {
                let mut k = i + 1;
                if toks.get(k).is_some_and(|x| x.text == "(") {
                    while toks.get(k).is_some_and(|x| x.text != ")") {
                        k += 1;
                    }
                    k += 1;
                }
                if toks
                    .get(k)
                    .is_some_and(|x| x.kind == TK::Sym && x.text == "#")
                {
                    return Outcome::Failed(anyhow!(
                        "unsupported continuous-assignment delay at {}:{}",
                        files[t.span.file as usize],
                        t.span.l1
                    ));
                }
            }
        }
    }
    for toks in &all_tokens {
        for t in toks {
            if t.kind == TK::Ident && (t.text == "specify" || t.text == "specparam") {
                return Outcome::Failed(anyhow!(
                    "unsupported timing specification at {}:{}",
                    files[t.span.file as usize],
                    t.span.l1
                ));
            }
        }
    }
    if let Some(m) = parsed.modules.iter().find(|m| m.outside_subset.is_some()) {
        return Outcome::Fallback(format!(
            "module {}: {}",
            m.name,
            m.outside_subset.clone().unwrap_or_default()
        ));
    }

    let parse_secs = started.elapsed().as_secs_f64();
    fabric_model::stage_timing::mark("native_lex_parse");
    if fabric_model::stage_timing::enabled() {
        eprintln!(
            "native_lex_parse lex_secs={lex_secs:.3} parse_secs={parse_only_secs:.3} tokens={} modules={}",
            all_tokens.iter().map(Vec::len).sum::<usize>(),
            parsed.modules.len()
        );
    }
    let elaborate_started = std::time::Instant::now();
    // declarations
    let mut declarations = BTreeMap::new();
    for m in &parsed.modules {
        let mut cells = Vec::new();
        declared_cells(&m.body, &files, &mut Vec::new(), &mut cells);
        if let Some(first) = declarations.get(&*m.name) {
            let first: &ModuleDeclaration = first;
            return Outcome::Failed(anyhow!(
                "duplicate module declaration {} at {} (first declared at {})",
                m.name,
                m.span.render(&files),
                first.source
            ));
        }
        declarations.insert(
            m.name.to_string(),
            ModuleDeclaration {
                name: m.name.to_string(),
                blackbox: m.blackbox,
                source: m.span.render(&files),
                parameters: m.params.iter().map(|p| p.name.to_string()).collect(),
                cells,
            },
        );
    }
    let top = input.project.manifest.top.as_str();
    let Some(top_decl) = declarations.get(top) else {
        return Outcome::Failed(anyhow!("explicit top is not a declared module"));
    };
    for name in input.parameters.keys() {
        if !top_decl.parameters.contains(name) {
            return Outcome::Failed(anyhow!("top has no parameter {name}"));
        }
    }
    let mut elab = Elab {
        defs: parsed.modules.iter().map(|m| (m.name.clone(), m)).collect(),
        files: &files,
        terms: TermTable::default(),
        created: BTreeMap::new(),
        ids: HashMap::new(),
        max_depth: input.max_depth,
        omit_index_copies: input.omit_index_copies,
        census: Census::default(),
    };
    let mut top_overrides = Vec::new();
    for (name, value) in input.parameters {
        let v = match value {
            ParameterValue::Integer(n) if *n < 0 => Val::int(64, true, i128::from(*n)),
            ParameterValue::Integer(n) => Val::int(32, true, i128::from(*n)),
            ParameterValue::String(s) => Val::string(s),
        };
        top_overrides.push((Arc::<str>::from(name.as_str()), v));
    }
    let top_name: Name = Arc::from(top);
    let result = elab
        .create(&top_name, &top_overrides, true)
        .and_then(|_| {
            fabric_model::stage_timing::mark("native_create_top");
            elab.settle(top)
        })
        .and_then(|_| {
            fabric_model::stage_timing::mark("native_settle");
            elab.finish(top)
        });
    fabric_model::stage_timing::mark("native_finish");
    elab.census.report();
    let done = match result {
        Ok(done) => done,
        Err(Fail::Out(why)) => return Outcome::Fallback(why),
        Err(Fail::Design(e)) => return Outcome::Failed(e),
    };
    let terms = std::mem::take(&mut elab.terms);
    let read_files = pre.read.clone();
    Outcome::Done(Box::new(Native {
        modules: done.modules,
        declarations,
        read_files,
        terms,
        children: done.children,
        term_of: done.term_of,
        children_by_term: done.children_by_term,
        provenance: done.provenance,
        defs: parsed.modules,
        files,
        parse_secs,
        elaborate_secs: elaborate_started.elapsed().as_secs_f64(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_matches_the_standard_vectors() {
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    }

    /// Names observed from the pinned Yosys: short text inline, long text hashed.
    #[test]
    fn derived_names_follow_yosys() {
        let int = |v: i128| Val::int(32, true, v);
        let one = [(Arc::<str>::from("LENGTH_MM"), int(2000))];
        assert_eq!(
            derived_name("rt_fiber", &one),
            "$paramod\\rt_fiber\\LENGTH_MM=s32'00000000000000000000011111010000"
        );
        let four = [
            (Arc::<str>::from("LEAVES"), int(2)),
            (Arc::<str>::from("SPINES"), int(1)),
            (Arc::<str>::from("LINKS_PER_PAIR"), int(4)),
            (Arc::<str>::from("LENGTH_MM"), int(8000)),
        ];
        assert_eq!(
            derived_name("rt_leaf_spine_links", &four),
            "$paramod$237397acc6a160b7ec40f313409e0f3509c3eb6d\\rt_leaf_spine_links"
        );
        assert_eq!(derived_name("plain", &[]), "plain");
        let s = [(Arc::<str>::from("T"), Val::string("zzz"))];
        assert_eq!(
            derived_name("mid", &s),
            "$paramod\\mid\\T=t24'011110100111101001111010"
        );
    }

    fn elaborate_text(source: &str) -> Native {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("design.v"), source).unwrap();
        std::fs::write(
            dir.path().join("design.json"),
            r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"]}"#,
        )
        .unwrap();
        let project = Project::load(dir.path().join("design.v")).unwrap();
        let sources = project.source_files.clone();
        let parameters = BTreeMap::new();
        match elaborate(&Input {
            project: &project,
            parameters: &parameters,
            sources: &sources,
            include_dirs: vec![],
            max_depth: 64,
            omit_index_copies: false,
        }) {
            Outcome::Done(native) => *native,
            Outcome::Fallback(why) => panic!("fallback: {why}"),
            Outcome::Failed(e) => panic!("failed: {e:#}"),
        }
    }

    #[test]
    fn generated_aliases_share_their_authored_item_path() {
        let native = elaborate_text(
            "module design;\n\
             wire [1:0] a, b;\n\
             genvar i;\n\
             generate for (i = 0; i < 2; i = i + 1) begin : copies\n\
               assign a[i] = b[i];\n\
             end endgenerate\n\
             endmodule",
        );
        let unions = &native.provenance["design"].unions;
        assert_eq!(unions.len(), 2);
        assert_eq!(unions[0].path, unions[1].path);
        assert!(Arc::ptr_eq(&unions[0].path, &unions[1].path));
    }

    #[test]
    fn case_arm_item_paths_resolve_to_the_authored_items() {
        let native = elaborate_text(
            "module design;\n\
             wire a, b, c, d;\n\
             case (0)\n\
               0: begin assign a = b; end\n\
               default: begin assign c = d; end\n\
             endcase\n\
             endmodule",
        );
        let def = native
            .defs
            .iter()
            .find(|def| &*def.name == "design")
            .unwrap();
        let case = def
            .body
            .iter()
            .find(|item| matches!(item.kind, ItemKind::Case { .. }))
            .unwrap();
        let ItemKind::Case { arms, .. } = &case.kind else {
            unreachable!()
        };
        assert_eq!(arms.len(), 2);
        for (arm_index, (_, block)) in arms.iter().enumerate() {
            let item = &block.items[0];
            assert_eq!(item.path[1], arm_index as u32);
            let resolved = item_at(&def.body, &item.path).unwrap();
            assert!(std::ptr::eq(resolved, item));
        }
        assert_ne!(arms[0].1.items[0].path, arms[1].1.items[0].path);
    }

    /// The value of a localparam of the top, as Yosys would carry it (signed per its flag).
    fn constant(native: &Native, name: &str) -> i128 {
        let net = &native.modules["design"].netnames[name];
        let mut v: i128 = 0;
        for (i, b) in net.bits.iter().enumerate() {
            if matches!(b, Bit::Constant(c) if c == "1") {
                v |= 1 << i;
            }
        }
        if net.signed != 0
            && matches!(net.bits.get(net.bits.len() - 1), Some(Bit::Constant(c)) if c == "1")
        {
            v -= 1 << net.bits.len();
        }
        v
    }

    #[test]
    fn integer_semantics_follow_verilog() {
        let native = elaborate_text(
            "module design;
    localparam A = -7 / 2;
    localparam B = -7 % 3;
    localparam C = 32'h7fffffff + 1;
    localparam D = 1 << 31;
    localparam E = 64'd1 << 40;
    localparam F = (5 > 3) ? 10 : 20;
    localparam signed [63:0] G = -5;
    localparam [3:0] H = 4'd15 + 4'd2;
    localparam I = {4'd3, 4'd5};
    localparam J = 7 / 2 * 2 + 7 % 2;
    localparam K = (2 + 3) * 4 - 6 / 3;
    localparam L = !0 + (3 != 3) + (2 <= 2);
endmodule
",
        );
        assert_eq!(constant(&native, "A"), -3, "division truncates toward zero");
        assert_eq!(
            constant(&native, "B"),
            -1,
            "% takes the sign of the dividend"
        );
        assert_eq!(
            constant(&native, "C"),
            0x8000_0000,
            "32-bit hex literal is unsigned"
        );
        assert_eq!(constant(&native, "D"), -(1 << 31));
        assert_eq!(
            constant(&native, "E"),
            1 << 40,
            "64-bit unsigned does not wrap"
        );
        assert_eq!(constant(&native, "F"), 10);
        assert_eq!(constant(&native, "G"), -5);
        assert_eq!(constant(&native, "H"), 1, "4-bit sum wraps");
        assert_eq!(constant(&native, "I"), 0x35);
        assert_eq!(constant(&native, "J"), 7);
        assert_eq!(constant(&native, "K"), 18);
        // every operand is one bit wide, so the sum 1 + 0 + 1 wraps
        assert_eq!(constant(&native, "L"), 0);
    }

    #[test]
    fn constant_functions_loop_call_and_write_vectors() {
        let native = elaborate_text(
            "module design;
    function integer digits;
        input integer x;
        integer n;
        begin
            n = 0;
            while (x > 0) begin n = n + 1; x = x / 10; end
            digits = n;
        end
    endfunction
    function [31:0] pack;
        input integer lo;
        integer i;
        begin
            pack = 0;
            for (i = 0; i < 4; i = i + 1) pack[i*8+:8] = lo + i;
        end
    endfunction
    function integer fact;
        input integer n;
        integer i;
        begin fact = 1; for (i = 2; i <= n; i = i + 1) fact = fact * i; end
    endfunction
    localparam A = digits(12345);
    localparam [31:0] B = pack(1);
    localparam C = fact(5) + digits(fact(5));
    localparam D = B[15:8];
endmodule
",
        );
        assert_eq!(constant(&native, "A"), 5);
        assert_eq!(constant(&native, "B"), 0x04030201);
        assert_eq!(constant(&native, "C"), 123);
        assert_eq!(constant(&native, "D"), 2);
    }

    /// Section 2: each item records the parameters and genvars its expressions read, through
    /// localparams and function arguments.
    #[test]
    fn items_record_the_parameters_and_genvars_they_read() {
        let native = elaborate_text(
            "(* blackbox, rt_spec = \"x.leaf\" *)
module leaf(inout wire p); endmodule
module design;
    parameter N = 2, ROT = 1;
    localparam M = N + 1;
    function integer f; input integer x; f = x + ROT; endfunction
    wire [M:0] bus;
    genvar i;
    for (i = 0; i < N; i = i + 1) begin : g
        leaf a(.p(bus[i]));
        leaf b(.p(bus[f(i)]));
    end
endmodule
",
        );
        let def = native.defs.iter().find(|m| &*m.name == "design").unwrap();
        let names = |deps: &BTreeSet<Name>| deps.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let family = def
            .body
            .iter()
            .find(|i| matches!(i.kind, ItemKind::Family { .. }))
            .unwrap();
        // the family's own bounds read N only
        assert_eq!(names(&family.deps), ["N"]);
        let ItemKind::Family { block, .. } = &family.kind else {
            unreachable!()
        };
        let place = |name: &str| {
            block
                .items
                .iter()
                .find(|i| matches!(&i.kind, ItemKind::Place(p) if &*p.name == name))
                .unwrap()
        };
        // `a` reads the bus and the genvar, not ROT; `b` reads ROT through the function
        assert_eq!(names(&place("a").deps), ["bus", "i"]);
        assert_eq!(names(&place("b").deps), ["ROT", "bus", "i"]);
        let wire = def
            .body
            .iter()
            .find(|i| matches!(&i.kind, ItemKind::Wire(w) if &*w.name == "bus"))
            .unwrap();
        assert_eq!(names(&wire.deps), ["N"], "the range reads M, which reads N");
    }

    #[test]
    fn terms_are_interned_and_children_count_families() {
        let native = elaborate_text(
            "(* blackbox, rt_spec = \"x.leaf\" *)
module leaf #(parameter K = 0)(inout wire p); endmodule
module row #(parameter N = 3)(inout wire [N-1:0] p);
    genvar i;
    for (i = 0; i < N; i = i + 1) begin : cells
        leaf #(.K(i % 2)) c(.p(p[i]));
    end
endmodule
module design;
    wire [3:0] a, b;
    row #(.N(4)) r0(.p(a));
    row #(.N(4)) r1(.p(b));
endmodule
",
        );
        // design, row N=4, leaf K=0, leaf K=1
        assert_eq!(native.modules.len(), 4);
        let design = &native.children["design"];
        assert_eq!(design.families.len(), 2, "two names, one child term");
        assert_eq!(design.by_term().len(), 1);
        assert_eq!(design.total(), 2);
        let row = native
            .children
            .iter()
            .find(|(name, _)| name.contains("row"))
            .unwrap()
            .1;
        assert_eq!(row.total(), 4);
        assert_eq!(row.by_term().values().copied().collect::<Vec<_>>(), [2, 2]);
        assert_eq!(row.families[0].pattern, "cells[].c");
    }
    /// The runs of one net of `design` after canonical numbering, and the same expanded per bit
    /// (the run form must state exactly the per-bit form).
    fn runs_of(mut native: Native, net: &str) -> usize {
        let raw = native.modules["design"].netnames[net].bits.clone();
        canonical_bits(&mut native.modules);
        let canonical = &native.modules["design"].netnames[net].bits;
        assert_eq!(canonical.len(), raw.len());
        assert_eq!(
            Bits::from_bits(canonical.iter()).runs().len(),
            canonical.runs().len(),
            "normal form"
        );
        canonical.runs().len()
    }

    #[test]
    fn slices_of_slices_are_runs_per_slice() {
        // The datacenter shape: S sections of K lanes, each section of `trunks` taken from one of
        // F far wires. Canonical numbering follows the port first, so `trunks` is one run and
        // each far wire is cut into its S slices (one run each, S runs; one run when F is 1,
        // where the slices continue each other).
        let source = |s: usize, f: usize, k: usize| {
            let mut text = format!("module design(inout wire [{}:0] trunks);\n", s * f * k - 1);
            for w in 0..f {
                text += &format!("wire [{}:0] far{w};\n", s * k - 1);
            }
            for sec in 0..s {
                for w in 0..f {
                    text += &format!(
                        "assign trunks[{}+:{k}] = far{w}[{}+:{k}];\n",
                        (sec * f + w) * k,
                        sec * k
                    );
                }
            }
            text + "endmodule\n"
        };
        for (s, f, k) in [(4, 2, 8), (16, 1, 8), (3, 4, 5)] {
            let n = elaborate_text(&source(s, f, k));
            assert_eq!(
                runs_of(n, "far0"),
                if f == 1 { 1 } else { s },
                "far wire, S={s} F={f} K={k}"
            );
            let n = elaborate_text(&source(s, f, k));
            assert_eq!(runs_of(n, "trunks"), 1);
        }
    }

    #[test]
    fn lane_groups_and_their_transpose() {
        // out[(i*J + j)*4 +: 4] = in[(j*N + i)*4 +: 4]: the transpose of N x J groups of 4 lanes.
        // One run for `out`, N*J runs for `in` (no two neighbouring groups stay neighbours when
        // N, J >= 2).
        let (n, j) = (3, 5);
        let source = format!(
            "module design(inout wire [{w}:0] out);
wire [{w}:0] in;
genvar i, j;
generate for (i = 0; i < {n}; i = i + 1) begin : a
  for (j = 0; j < {j}; j = j + 1) begin : b
    assign out[(i*{j}+j)*4 +: 4] = in[(j*{n}+i)*4 +: 4];
  end
end endgenerate
endmodule
",
            w = n * j * 4 - 1
        );
        assert_eq!(runs_of(elaborate_text(&source), "out"), 1);
        assert_eq!(runs_of(elaborate_text(&source), "in"), n * j);
        // The straight copy of the same groups is one run.
        let straight = source.replace("in[(j*3+i)*4 +: 4]", "in[(i*5+j)*4 +: 4]");
        assert_eq!(runs_of(elaborate_text(&straight), "in"), 1);
    }

    #[test]
    fn single_bit_rotation_is_one_run_per_bit() {
        // spines[((x + C*i) % S)*4 + i] = trunks[x*4 + i]: neighbours never stay neighbours, so
        // `trunks` is S*4 runs (formula: S * 4) and `spines` is one.
        let (s, c) = (5, 1);
        let source = format!(
            "module design(inout wire [{w}:0] spines);
wire [{w}:0] trunks;
genvar x, i;
generate for (x = 0; x < {s}; x = x + 1) begin : a
  for (i = 0; i < 4; i = i + 1) begin : b
    assign spines[((x+{c}*i)%{s})*4+i] = trunks[x*4+i];
  end
end endgenerate
endmodule
",
            w = s * 4 - 1
        );
        assert_eq!(runs_of(elaborate_text(&source), "spines"), 1);
        assert_eq!(runs_of(elaborate_text(&source), "trunks"), s * 4);
    }

    #[test]
    fn a_shift_a_reversal_and_a_constant() {
        let n = elaborate_text(
            "module design;
wire [7:0] a, b;
assign a[7:1] = b[6:0];
wire [3:0] r, q;
assign r = {q[0], q[1], q[2], q[3]};
wire [7:0] z;
assign z[3:0] = 4'b0110;
assign z[7:4] = 0;
endmodule
",
        );
        let mut canonical = n.modules.clone();
        canonical_bits(&mut canonical);
        let m = &canonical["design"];
        let flat = |net: &str| -> Vec<Bit> { m.netnames[net].bits.iter().collect() };
        // b[6:0] is a[7:1]: a[1..8] are b[0..7] and a[0] stands alone
        let (a, b) = (flat("a"), flat("b"));
        assert_eq!(a[1..], b[..7]);
        assert_ne!(a[0], b[0]);
        // a reversal
        let (r, q) = (flat("r"), flat("q"));
        assert_eq!(r.iter().rev().cloned().collect::<Vec<_>>(), q);
        // a constant, the low nibble 0110 (LSB first 0,1,1,0) and a zero nibble
        let z = flat("z");
        let text: String = z
            .iter()
            .map(|b| match b {
                Bit::Constant(c) => c.clone(),
                Bit::Wire(_) => "w".into(),
            })
            .collect();
        assert_eq!(text, "01100000");
        // 0 1 1 0 0 0 0 0: runs "0", "11", "00000"
        assert_eq!(m.netnames["z"].bits.runs().len(), 3);
    }

    #[test]
    fn canonical_bits_equals_its_per_bit_oracle_on_overlapping_assigns() {
        // Overlapping slice assigns and a constant pad: the run-based renumbering is the per-bit one.
        // (The reader against an independent per-bit net partition is the Yosys differential.)
        let n = elaborate_text(
            "module design;
wire [15:0] a, b, c;
assign a[11:4] = b[7:0];
assign b[15:8] = c[7:0];
assign c[15:0] = a[7:0];
assign a[15:12] = 2'b11;
endmodule
",
        );
        let mut canonical = n.modules.clone();
        canonical_bits(&mut canonical);
        let mut per_bit = n.modules.clone();
        canonical_bits_per_bit(&mut per_bit);
        for (name, net) in &canonical["design"].netnames {
            assert_eq!(net.bits, per_bit["design"].netnames[name].bits, "{name}");
        }
    }
}
