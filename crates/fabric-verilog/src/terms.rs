//! The term IR of RT-ARCH-814 section 1: modules as expressions, blocks as interned terms.
//!
//! A [`ModuleDef`] is one parsed module: parameters, ports and a body built from four operators
//! (placement, indexed family, choice, wiring) plus the declarations they read. It is never
//! expanded here. A [`Term`] is a module applied to a canonical concrete parameter binding; two
//! placements are the same block because they intern to the same [`TermId`]. [`Children`] lists the
//! child terms a term places, partitioned by index family, with their multiplicities.
//!
//! The parser (`vparse`) produces `ModuleDef`s, the evaluator (`veval`) builds terms and their
//! derived module data per (module, parameters), and every item records the parameters and
//! genvars its expressions read ([`Item::deps`]) for the dependence analysis of step 3.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

pub type Name = Arc<str>;

/// A source range: file index into the design's file table, start line and column, end line and
/// column (end column exclusive, as Yosys prints `file:l1.c1-l2.c2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Span {
    pub file: u32,
    pub l1: u32,
    pub c1: u32,
    pub l2: u32,
    pub c2: u32,
}
impl Span {
    pub fn to(self, end: Span) -> Span {
        Span {
            file: self.file,
            l1: self.l1,
            c1: self.c1,
            l2: end.l2,
            c2: end.c2,
        }
    }
    pub fn render(&self, files: &[String]) -> String {
        format!(
            "{}:{}.{}-{}.{}",
            files[self.file as usize], self.l1, self.c1, self.l2, self.c2
        )
    }
}

/// A numeric literal as written. `width` is `None` for an unsized one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lit {
    pub width: Option<u32>,
    pub signed: bool,
    /// Value bits, least significant first; at most `width` of them when sized.
    pub bits: Vec<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Plus,
    Not,
    LogNot,
    RedAnd,
    RedOr,
    RedXor,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    LogAnd,
    LogOr,
    And,
    Or,
    Xor,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(Lit),
    Str(String),
    Ident(Name),
    Index(Box<Expr>, Box<Expr>),
    /// `a[hi:lo]`
    Part(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `a[base +: width]`
    PlusPart(Box<Expr>, Box<Expr>, Box<Expr>),
    Concat(Vec<Expr>),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(Name, Vec<Expr>),
}

/// Bit-level wiring expression: the same grammar, read as a signal rather than a number.
pub type BitExpr = Expr;

#[derive(Debug, Clone, PartialEq)]
pub struct Range {
    pub msb: Expr,
    pub lsb: Expr,
}

/// A declared type: `integer`, or `reg`/`wire` with an optional range and sign.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeclType {
    pub range: Option<Range>,
    pub signed: bool,
    pub integer: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Assign(LValue, Expr),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    For(Box<Stmt>, Expr, Box<Stmt>, Box<Stmt>),
    While(Expr, Box<Stmt>),
    Block(Vec<Stmt>),
    Empty,
}
#[derive(Debug, Clone, PartialEq)]
pub struct LValue {
    pub name: Name,
    pub select: Option<Select>,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Select {
    Bit(Expr),
    Part(Expr, Expr),
    Plus(Expr, Expr),
}

/// A constant function. It sees the module's parameters and localparams as free names.
#[derive(Debug, Clone, PartialEq)]
pub struct FnDef {
    pub name: Name,
    pub ret: DeclType,
    pub args: Vec<(Name, DeclType)>,
    pub locals: Vec<(Name, DeclType)>,
    pub body: Stmt,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// Authored label; `None` for an unnamed block (numbered `genblkN` when elaborated).
    pub name: Option<Name>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub name: Name,
    pub module: Name,
    pub bindings: Vec<(Name, Expr)>,
    /// Named connections; `None` is an empty `.p()`.
    pub conns: Vec<(Name, Option<BitExpr>)>,
    pub span: Span,
    pub module_span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WireDecl {
    pub name: Name,
    pub ty: DeclType,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ItemKind {
    /// One child term under a local name.
    Place(Place),
    /// `for (i = init; cond; i = step) block`: a product over the index domain.
    Family {
        index: Name,
        init: Expr,
        cond: Expr,
        step: Expr,
        block: Block,
        span: Span,
    },
    /// `if (cond) then else otherwise`, selected when the term is built.
    Choice {
        cond: Expr,
        then: Block,
        otherwise: Option<Block>,
        span: Span,
    },
    /// `case (sel)`: arms in order, each with its label expressions; `None` labels are `default`.
    Case {
        sel: Expr,
        arms: Vec<(Option<Vec<Expr>>, Block)>,
        span: Span,
    },
    /// `assign lhs = rhs`: a relation over pin bits.
    Alias {
        lhs: BitExpr,
        rhs: BitExpr,
        span: Span,
    },
    /// `localparam`: a named constant.
    Local {
        name: Name,
        ty: DeclType,
        value: Expr,
        span: Span,
    },
    Wire(WireDecl),
    Genvar(Vec<Name>),
}

/// A body item with the names it reads (parameters, genvars and localparams, resolved through
/// localparams and function arguments to parameters and genvars by [`ModuleDef::resolve_deps`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub kind: ItemKind,
    pub reads: BTreeSet<Name>,
    pub deps: BTreeSet<Name>,
    /// The item's index path in its module body, shared by every generated instance.
    pub path: Arc<[u32]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParamDecl {
    pub name: Name,
    pub ty: DeclType,
    pub default: Expr,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq)]
pub struct PortDecl {
    pub name: Name,
    pub dir: Name,
    pub ty: DeclType,
    pub span: Span,
}

/// A module attribute: `(* name = value *)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Attr {
    pub name: Name,
    pub value: Option<Expr>,
    pub span: Span,
    pub value_span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModuleDef {
    pub name: Name,
    pub params: Vec<ParamDecl>,
    pub ports: Vec<PortDecl>,
    pub attrs: Vec<Attr>,
    pub body: Vec<Item>,
    pub functions: Vec<Arc<FnDef>>,
    pub blackbox: bool,
    pub span: Span,
    /// Set when the module uses a construct the native reader does not cover; the design then
    /// takes the Yosys path as a whole.
    pub outside_subset: Option<String>,
}

impl ModuleDef {
    /// Record each item's path and the parameters and genvars it reads through localparams,
    /// wire declarations' ranges and constant functions.
    pub fn resolve_deps(&mut self) {
        let resolver = self.resolver(false);
        fn walk(items: &mut [Item], resolver: &Resolver, path: &mut Vec<u32>) {
            for (index, item) in items.iter_mut().enumerate() {
                path.push(index as u32);
                item.path = Arc::from(path.as_slice());
                item.reads = item_reads(&item.kind);
                item.deps = resolver.resolve(&item.reads);
                let mut block = |arm, body: &mut Block| {
                    path.push(arm);
                    walk(&mut body.items, resolver, path);
                    path.pop();
                };
                match &mut item.kind {
                    ItemKind::Family { block: body, .. } => block(0, body),
                    ItemKind::Choice {
                        then, otherwise, ..
                    } => {
                        block(0, then);
                        if let Some(body) = otherwise {
                            block(1, body);
                        }
                    }
                    ItemKind::Case { arms, .. } => {
                        for (arm, (_, body)) in arms.iter_mut().enumerate() {
                            block(arm as u32, body);
                        }
                    }
                    _ => {}
                }
                path.pop();
            }
        }
        walk(&mut self.body, &resolver, &mut Vec::new());
    }

    /// The resolver of this module's names to the parameters and genvars they stand for. A
    /// localparam declared in two generate blocks under one name reads the union of both
    /// definitions. With `through_declarations`, a wire or port name also reads the names in its
    /// declared range, so an item that connects `bus` depends on whatever sizes `bus`.
    pub fn resolver(&self, through_declarations: bool) -> Resolver {
        let mut local_reads: HashMap<Name, BTreeSet<Name>> = HashMap::new();
        collect_locals(&self.body, &mut local_reads);
        if through_declarations {
            fn wires(items: &[Item], out: &mut HashMap<Name, BTreeSet<Name>>) {
                for item in items {
                    match &item.kind {
                        ItemKind::Wire(w) => {
                            let mut r = BTreeSet::new();
                            type_reads(&w.ty, &mut r);
                            out.entry(w.name.clone()).or_default().extend(r);
                        }
                        ItemKind::Family { block, .. } => wires(&block.items, out),
                        ItemKind::Choice {
                            then, otherwise, ..
                        } => {
                            wires(&then.items, out);
                            if let Some(o) = otherwise {
                                wires(&o.items, out);
                            }
                        }
                        ItemKind::Case { arms, .. } => {
                            arms.iter().for_each(|(_, b)| wires(&b.items, out))
                        }
                        _ => {}
                    }
                }
            }
            wires(&self.body, &mut local_reads);
            for p in &self.ports {
                let mut r = BTreeSet::new();
                type_reads(&p.ty, &mut r);
                local_reads.entry(p.name.clone()).or_default().extend(r);
            }
        }
        let fn_reads: HashMap<Name, BTreeSet<Name>> = self
            .functions
            .iter()
            .map(|f| {
                let mut reads = BTreeSet::new();
                fn_body_reads(&f.body, &mut reads);
                for (_, t) in f.locals.iter().chain(f.args.iter()) {
                    type_reads(t, &mut reads);
                }
                type_reads(&f.ret, &mut reads);
                for (n, _) in f.locals.iter().chain(f.args.iter()) {
                    reads.remove(n);
                }
                reads.remove(&f.name);
                (f.name.clone(), reads)
            })
            .collect();
        Resolver {
            local_reads,
            fn_reads,
        }
    }
}

/// Resolves the names an expression reads to the parameters and genvars underneath them.
pub struct Resolver {
    local_reads: HashMap<Name, BTreeSet<Name>>,
    fn_reads: HashMap<Name, BTreeSet<Name>>,
}
impl Resolver {
    /// The names left after following localparams, functions (and declarations, if asked for):
    /// parameters, genvars, and any name nothing defines.
    pub fn resolve(&self, reads: &BTreeSet<Name>) -> BTreeSet<Name> {
        let mut out = BTreeSet::new();
        let mut work: Vec<Name> = reads.iter().cloned().collect();
        let mut seen: BTreeSet<Name> = BTreeSet::new();
        while let Some(n) = work.pop() {
            if !seen.insert(n.clone()) {
                continue;
            }
            if let Some(r) = self.local_reads.get(&n) {
                work.extend(r.iter().cloned());
            } else if let Some(r) = self.fn_reads.get(&n) {
                work.extend(r.iter().cloned());
            } else {
                out.insert(n);
            }
        }
        out
    }
}

fn collect_locals(items: &[Item], out: &mut HashMap<Name, BTreeSet<Name>>) {
    for item in items {
        match &item.kind {
            ItemKind::Local {
                name, ty, value, ..
            } => {
                let mut r = BTreeSet::new();
                expr_reads(value, &mut r);
                type_reads(ty, &mut r);
                out.entry(name.clone()).or_default().extend(r);
            }
            ItemKind::Family { block, .. } => collect_locals(&block.items, out),
            ItemKind::Choice {
                then, otherwise, ..
            } => {
                collect_locals(&then.items, out);
                if let Some(o) = otherwise {
                    collect_locals(&o.items, out);
                }
            }
            ItemKind::Case { arms, .. } => {
                for (_, b) in arms {
                    collect_locals(&b.items, out);
                }
            }
            _ => {}
        }
    }
}

fn type_reads(t: &DeclType, out: &mut BTreeSet<Name>) {
    if let Some(r) = &t.range {
        expr_reads(&r.msb, out);
        expr_reads(&r.lsb, out);
    }
}

/// The identifiers an expression mentions (function names included).
pub fn expr_reads(e: &Expr, out: &mut BTreeSet<Name>) {
    match e {
        Expr::Num(_) | Expr::Str(_) => {}
        Expr::Ident(n) => {
            out.insert(n.clone());
        }
        Expr::Index(a, b) | Expr::Binary(_, a, b) => {
            expr_reads(a, out);
            expr_reads(b, out);
        }
        Expr::Part(a, b, c) | Expr::PlusPart(a, b, c) | Expr::Cond(a, b, c) => {
            expr_reads(a, out);
            expr_reads(b, out);
            expr_reads(c, out);
        }
        Expr::Concat(v) => v.iter().for_each(|x| expr_reads(x, out)),
        Expr::Unary(_, a) => expr_reads(a, out),
        Expr::Call(n, args) => {
            out.insert(n.clone());
            args.iter().for_each(|x| expr_reads(x, out));
        }
    }
}

fn fn_body_reads(s: &Stmt, out: &mut BTreeSet<Name>) {
    match s {
        Stmt::Assign(l, e) => {
            expr_reads(e, out);
            match &l.select {
                Some(Select::Bit(a)) => expr_reads(a, out),
                Some(Select::Part(a, b)) | Some(Select::Plus(a, b)) => {
                    expr_reads(a, out);
                    expr_reads(b, out);
                }
                None => {}
            }
        }
        Stmt::If(c, t, e) => {
            expr_reads(c, out);
            fn_body_reads(t, out);
            if let Some(e) = e {
                fn_body_reads(e, out);
            }
        }
        Stmt::For(i, c, s2, b) => {
            fn_body_reads(i, out);
            expr_reads(c, out);
            fn_body_reads(s2, out);
            fn_body_reads(b, out);
        }
        Stmt::While(c, b) => {
            expr_reads(c, out);
            fn_body_reads(b, out);
        }
        Stmt::Block(v) => v.iter().for_each(|x| fn_body_reads(x, out)),
        Stmt::Empty => {}
    }
}

pub fn item_reads(kind: &ItemKind) -> BTreeSet<Name> {
    let mut r = BTreeSet::new();
    match kind {
        ItemKind::Place(p) => {
            p.bindings.iter().for_each(|(_, e)| expr_reads(e, &mut r));
            p.conns
                .iter()
                .filter_map(|(_, e)| e.as_ref())
                .for_each(|e| expr_reads(e, &mut r));
        }
        ItemKind::Family {
            index,
            init,
            cond,
            step,
            ..
        } => {
            expr_reads(init, &mut r);
            expr_reads(cond, &mut r);
            expr_reads(step, &mut r);
            r.remove(index);
        }
        ItemKind::Choice { cond, .. } => expr_reads(cond, &mut r),
        ItemKind::Case { sel, arms, .. } => {
            expr_reads(sel, &mut r);
            for (labels, _) in arms {
                labels.iter().flatten().for_each(|e| expr_reads(e, &mut r));
            }
        }
        ItemKind::Alias { lhs, rhs, .. } => {
            expr_reads(lhs, &mut r);
            expr_reads(rhs, &mut r);
        }
        ItemKind::Local { value, ty, .. } => {
            expr_reads(value, &mut r);
            type_reads(ty, &mut r);
        }
        ItemKind::Wire(w) => type_reads(&w.ty, &mut r),
        ItemKind::Genvar(_) => {}
    }
    r
}

/// A concrete parameter value in a term's binding: width, sign, bits (least significant first)
/// and whether it was written as a string.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BoundValue {
    pub width: u32,
    pub signed: bool,
    pub string: bool,
    pub bits: Vec<bool>,
}

/// A module applied to canonical concrete parameters (declaration order).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Term {
    pub module: Name,
    pub bindings: Vec<(Name, BoundValue)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TermId(pub u32);

/// Term interning: the same module with the same bindings is the same term.
#[derive(Debug, Default, Clone)]
pub struct TermTable {
    terms: Vec<Term>,
    ids: HashMap<Term, TermId>,
}
impl TermTable {
    pub fn intern(&mut self, term: Term) -> TermId {
        if let Some(id) = self.ids.get(&term) {
            return *id;
        }
        let id = TermId(self.terms.len() as u32);
        self.ids.insert(term.clone(), id);
        self.terms.push(term);
        id
    }
    pub fn get(&self, id: TermId) -> &Term {
        &self.terms[id.0 as usize]
    }
    /// A new term that is a copy of `of` and is not interned: a type derived from `of` by the
    /// term build (the switch tier of one instance, RT-ARCH-1017) shares its module and bindings.
    pub fn derive_from(&mut self, of: TermId) -> TermId {
        let id = TermId(self.terms.len() as u32);
        self.terms.push(self.terms[of.0 as usize].clone());
        id
    }
    pub fn len(&self) -> usize {
        self.terms.len()
    }
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }
}

/// The child terms a term places under one local path pattern: a plain placement is a family of
/// one; an indexed family partitions its index domain by the term each index yields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildFamily {
    /// Authored path below the parent, with `[]` where an index belongs (`rows[].cable`).
    pub pattern: String,
    pub child: TermId,
    /// How many placements of the pattern yield this child term.
    pub multiplicity: u64,
}
/// `Children(t)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Children {
    pub families: Vec<ChildFamily>,
}
impl Children {
    pub fn total(&self) -> u64 {
        self.families.iter().map(|f| f.multiplicity).sum()
    }
    /// Multiplicity per child term, over all patterns.
    pub fn by_term(&self) -> BTreeMap<TermId, u64> {
        let mut m = BTreeMap::new();
        for f in &self.families {
            *m.entry(f.child).or_insert(0) += f.multiplicity;
        }
        m
    }
}
