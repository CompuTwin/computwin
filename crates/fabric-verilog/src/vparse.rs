//! Recursive-descent parser for the structural Verilog subset (RT-ARCH-814 step 2).
//!
//! It covers exactly what the measured corpus uses (section 6 of the ticket): parameters, ANSI
//! ports, `localparam`, `wire`, `assign`, named-port instances with named `#()` overrides,
//! generate `for`/`if`/`case`, constant functions, the operators in [`crate::terms`], and the
//! attributes `rt_spec` and `blackbox`. A blackbox module keeps its header and skips its body.
//! Any other construct marks the module outside the subset and names the construct; the design
//! then takes the Yosys path as a whole.
use crate::terms::*;
use crate::vlex::{Tok, TK};
use std::collections::BTreeSet;
use std::sync::Arc;

/// A finding the Yosys path reports while reading the sources, kept in source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diag {
    UnknownAttribute {
        attribute: String,
        module: String,
        span: Span,
    },
    Behavioral {
        kind: &'static str,
        span: Span,
    },
    /// A module declared a second time, raised after the second declaration's body.
    Duplicate {
        module: String,
        span: Span,
    },
}

#[derive(Debug)]
pub struct Parsed {
    pub modules: Vec<ModuleDef>,
    pub diags: Vec<Diag>,
}

type R<T> = Result<T, String>;

fn outside<T>(what: impl Into<String>) -> R<T> {
    Err(what.into())
}

struct P<'a> {
    toks: &'a [Tok],
    pos: usize,
    diags: Vec<Diag>,
    module: String,
    in_blackbox: bool,
}

fn name(s: &str) -> Name {
    Arc::from(s)
}

/// Parse one lexed file into modules. A module that fails to parse becomes a stub marked outside
/// the subset; parsing continues after its `endmodule`.
pub fn parse_file(toks: &[Tok], parsed: &mut Parsed, seen: &mut BTreeSet<String>) {
    let mut p = P {
        toks,
        pos: 0,
        diags: Vec::new(),
        module: String::new(),
        in_blackbox: false,
    };
    while p.pos < toks.len() {
        let start = p.pos;
        match p.parse_module_unit() {
            Ok(Some(mut m)) => {
                m.resolve_deps();
                if !seen.insert(m.name.to_string()) {
                    p.diags.push(Diag::Duplicate {
                        module: m.name.to_string(),
                        span: m.span,
                    });
                }
                parsed.modules.push(m);
            }
            Ok(None) => {}
            Err(reason) => {
                // Skip to the module's `endmodule` and keep a stub.
                let mut q = start;
                let mut modname = String::from("<unknown>");
                let mut span = toks[start].span;
                while q < toks.len() {
                    if toks[q].kind == TK::Ident && toks[q].text == "module" && q + 1 < toks.len() {
                        modname = toks[q + 1].text.clone();
                        span = toks[q].span;
                        break;
                    }
                    q += 1;
                }
                let mut end = p.pos.max(q);
                while end < toks.len()
                    && !(toks[end].kind == TK::Ident && toks[end].text == "endmodule")
                {
                    end += 1;
                }
                if end < toks.len() {
                    span = span.to(toks[end].span);
                }
                p.pos = (end + 1).min(toks.len());
                parsed.modules.push(ModuleDef {
                    name: name(&modname),
                    params: vec![],
                    ports: vec![],
                    attrs: vec![],
                    body: vec![],
                    functions: vec![],
                    blackbox: false,
                    span,
                    outside_subset: Some(reason),
                });
                if !seen.insert(modname.clone()) {
                    p.diags.push(Diag::Duplicate {
                        module: modname,
                        span,
                    });
                }
            }
        }
    }
    parsed.diags.append(&mut p.diags);
}

impl<'a> P<'a> {
    fn peek(&self) -> Option<&'a Tok> {
        self.toks.get(self.pos)
    }
    fn peek_at(&self, k: usize) -> Option<&'a Tok> {
        self.toks.get(self.pos + k)
    }
    fn is_sym(&self, s: &str) -> bool {
        self.peek()
            .is_some_and(|t| t.kind == TK::Sym && t.text == s)
    }
    fn is_kw(&self, s: &str) -> bool {
        self.peek()
            .is_some_and(|t| t.kind == TK::Ident && t.text == s)
    }
    fn is_kw_at(&self, k: usize, s: &str) -> bool {
        self.peek_at(k)
            .is_some_and(|t| t.kind == TK::Ident && t.text == s)
    }
    fn eat_sym(&mut self, s: &str) -> bool {
        if self.is_sym(s) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn eat_kw(&mut self, s: &str) -> bool {
        if self.is_kw(s) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect_sym(&mut self, s: &str) -> R<Tok> {
        if self.is_sym(s) {
            self.pos += 1;
            Ok(self.toks[self.pos - 1].clone())
        } else {
            let at = self.peek().map(|t| t.text.clone()).unwrap_or_default();
            outside(format!("syntax: expected `{s}` near `{at}`"))
        }
    }
    fn expect_kw(&mut self, s: &str) -> R<Tok> {
        if self.is_kw(s) {
            self.pos += 1;
            Ok(self.toks[self.pos - 1].clone())
        } else {
            let at = self.peek().map(|t| t.text.clone()).unwrap_or_default();
            outside(format!("syntax: expected `{s}` near `{at}`"))
        }
    }
    fn ident(&mut self) -> R<Tok> {
        match self.peek() {
            Some(t) if t.kind == TK::Ident && !is_reserved(&t.text) => {
                self.pos += 1;
                Ok(t.clone())
            }
            Some(t) => outside(format!("syntax: expected identifier near `{}`", t.text)),
            None => outside("syntax: unexpected end of file"),
        }
    }
    fn prev_span(&self) -> Span {
        self.toks[self.pos - 1].span
    }

    // ---- modules -------------------------------------------------------------------------

    fn parse_attrs(&mut self) -> R<Vec<Attr>> {
        let mut attrs = Vec::new();
        while self.is_sym("(*") {
            self.pos += 1;
            loop {
                let n = self.ident_any()?;
                let (value, value_span) = if self.eat_sym("=") {
                    let start = self.peek().map(|t| t.span).unwrap_or(n.span);
                    let e = self.expr()?;
                    (Some(e), start.to(self.prev_span()))
                } else {
                    (None, n.span)
                };
                attrs.push(Attr {
                    name: name(&n.text),
                    value,
                    span: n.span,
                    value_span,
                });
                if !self.eat_sym(",") {
                    break;
                }
            }
            self.expect_sym("*)")?;
        }
        Ok(attrs)
    }
    fn ident_any(&mut self) -> R<Tok> {
        match self.peek() {
            Some(t) if t.kind == TK::Ident => {
                self.pos += 1;
                Ok(t.clone())
            }
            _ => outside("syntax: expected identifier"),
        }
    }

    fn parse_module_unit(&mut self) -> R<Option<ModuleDef>> {
        let attrs = self.parse_attrs()?;
        if !self.is_kw("module") {
            let t = self.peek().map(|t| t.text.clone()).unwrap_or_default();
            return outside(format!("top-level construct `{t}`"));
        }
        let module_tok = self.expect_kw("module")?;
        let name_tok = self.ident()?;
        self.module = name_tok.text.clone();
        let mut blackbox = false;
        let mut seen_bb_attr = false;
        for a in &attrs {
            if &*a.name == "blackbox" {
                seen_bb_attr = true;
                blackbox = match &a.value {
                    None => true,
                    Some(Expr::Num(l)) => l.bits.iter().any(|b| *b),
                    Some(_) => return outside("blackbox attribute with a non-literal value"),
                };
            }
            if a.name.starts_with("rt_") && &*a.name != "rt_spec" {
                self.diags.push(Diag::UnknownAttribute {
                    attribute: a.name.to_string(),
                    module: name_tok.text.clone(),
                    span: a.value_span,
                });
            } else if !a.name.starts_with("rt_") && &*a.name != "blackbox" {
                return outside(format!("attribute `{}`", a.name));
            }
        }
        let _ = seen_bb_attr;
        self.in_blackbox = blackbox;
        let mut m = ModuleDef {
            name: name(&name_tok.text),
            params: vec![],
            ports: vec![],
            attrs,
            body: vec![],
            functions: vec![],
            blackbox,
            span: module_tok.span,
            outside_subset: None,
        };
        // header parameters
        if self.eat_sym("#") {
            self.expect_sym("(")?;
            self.parse_param_list(&mut m.params, ")")?;
            self.expect_sym(")")?;
        }
        if self.eat_sym("(") {
            if !self.is_sym(")") {
                self.parse_ports(&mut m.ports)?;
            }
            self.expect_sym(")")?;
        }
        self.expect_sym(";")?;
        if blackbox {
            // Keep header and parameters; skip the body.
            while !self.is_kw("endmodule") {
                if self.peek().is_none() {
                    return outside("syntax: missing endmodule");
                }
                self.pos += 1;
            }
            let end = self.expect_kw("endmodule")?;
            m.span = m.span.to(end.span);
            return Ok(Some(m));
        }
        let mut body = Vec::new();
        while !self.is_kw("endmodule") {
            if self.peek().is_none() {
                return outside("syntax: missing endmodule");
            }
            self.parse_item(&mut body, &mut m.functions, &mut m.params, true)?;
        }
        let end = self.expect_kw("endmodule")?;
        m.span = m.span.to(end.span);
        m.body = body;
        Ok(Some(m))
    }

    /// `parameter [signed] [range] A = e, B = e, parameter C = e` up to `stop`.
    fn parse_param_list(&mut self, out: &mut Vec<ParamDecl>, stop: &str) -> R<()> {
        let mut ty = DeclType::default();
        loop {
            if self.eat_kw("parameter") {
                ty = self.parse_type_opt()?;
            }
            let n = self.ident()?;
            self.expect_sym("=")?;
            let default = self.expr()?;
            out.push(ParamDecl {
                name: name(&n.text),
                ty: ty.clone(),
                default,
                span: n.span,
            });
            if self.is_sym(stop) {
                return Ok(());
            }
            if !self.eat_sym(",") {
                return Ok(());
            }
        }
    }

    /// `[signed] [range]` or `integer`.
    fn parse_type_opt(&mut self) -> R<DeclType> {
        let mut ty = DeclType::default();
        if self.eat_kw("integer") {
            ty.integer = true;
            ty.signed = true;
            return Ok(ty);
        }
        if self.is_kw("real") || self.is_kw("realtime") || self.is_kw("time") {
            return outside("real/time parameter or variable");
        }
        if self.eat_kw("signed") {
            ty.signed = true;
        }
        if self.is_sym("[") {
            ty.range = Some(self.parse_range()?);
        }
        Ok(ty)
    }

    fn parse_range(&mut self) -> R<Range> {
        self.expect_sym("[")?;
        let msb = self.expr()?;
        self.expect_sym(":")?;
        let lsb = self.expr()?;
        self.expect_sym("]")?;
        Ok(Range { msb, lsb })
    }

    fn parse_ports(&mut self, out: &mut Vec<PortDecl>) -> R<()> {
        let mut dir: Option<Name> = None;
        let mut ty = DeclType::default();
        loop {
            if self.is_kw("input") || self.is_kw("output") || self.is_kw("inout") {
                let d = self.ident_any()?;
                dir = Some(name(&d.text));
                if self.is_kw("reg") {
                    return outside("`reg` port");
                }
                self.eat_kw("wire");
                ty = self.parse_type_opt()?;
            }
            let Some(d) = dir.clone() else {
                return outside("non-ANSI port list");
            };
            let n = self.ident()?;
            if self.is_sym("[") {
                return outside("array port");
            }
            out.push(PortDecl {
                name: name(&n.text),
                dir: d,
                ty: ty.clone(),
                span: n.span,
            });
            if !self.eat_sym(",") {
                return Ok(());
            }
        }
    }

    // ---- items ---------------------------------------------------------------------------

    fn parse_item(
        &mut self,
        out: &mut Vec<Item>,
        fns: &mut Vec<Arc<FnDef>>,
        params: &mut Vec<ParamDecl>,
        module_level: bool,
    ) -> R<()> {
        let item = |kind| Item {
            kind,
            reads: BTreeSet::new(),
            deps: BTreeSet::new(),
            path: Arc::from([]),
        };
        let Some(t) = self.peek() else {
            return outside("syntax: unexpected end of file");
        };
        if t.kind == TK::Sym {
            if t.text == ";" {
                self.pos += 1;
                return Ok(());
            }
            if t.text == "(*" {
                return outside("attribute on a module item");
            }
            return outside(format!("syntax: unexpected `{}`", t.text));
        }
        if t.kind != TK::Ident {
            return outside("syntax: unexpected token");
        }
        match t.text.as_str() {
            "wire" => {
                self.pos += 1;
                if self.is_kw("signed") || self.is_sym("[") {
                    // type parsed below
                }
                let ty = self.parse_type_opt()?;
                loop {
                    let n = self.ident()?;
                    if self.is_sym("[") {
                        return outside("array declaration");
                    }
                    if self.is_sym("=") {
                        return outside("net declaration assignment");
                    }
                    out.push(item(ItemKind::Wire(WireDecl {
                        name: name(&n.text),
                        ty: ty.clone(),
                        span: n.span,
                    })));
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.expect_sym(";")?;
            }
            "localparam" => {
                self.pos += 1;
                let ty = self.parse_type_opt()?;
                loop {
                    let n = self.ident()?;
                    self.expect_sym("=")?;
                    let value = self.expr()?;
                    out.push(item(ItemKind::Local {
                        name: name(&n.text),
                        ty: ty.clone(),
                        value,
                        span: n.span,
                    }));
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.expect_sym(";")?;
            }
            "parameter" => {
                if !module_level {
                    return outside("`parameter` inside a generate block");
                }
                self.pos += 1;
                let mut ty = self.parse_type_opt()?;
                loop {
                    let n = self.ident()?;
                    self.expect_sym("=")?;
                    let default = self.expr()?;
                    params.push(ParamDecl {
                        name: name(&n.text),
                        ty: ty.clone(),
                        default,
                        span: n.span,
                    });
                    if !self.eat_sym(",") {
                        break;
                    }
                    if self.is_kw("parameter") {
                        self.pos += 1;
                        ty = self.parse_type_opt()?;
                    }
                }
                self.expect_sym(";")?;
            }
            "genvar" => {
                self.pos += 1;
                let mut names = vec![];
                loop {
                    names.push(name(&self.ident()?.text));
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.expect_sym(";")?;
                out.push(item(ItemKind::Genvar(names)));
            }
            "assign" => {
                let at = t.span;
                self.pos += 1;
                if self.is_sym("#") || self.is_sym("(") {
                    return outside(format!("assign delay or drive strength at line {}", at.l1));
                }
                loop {
                    let lhs = self.expr()?;
                    self.expect_sym("=")?;
                    let rhs = self.expr()?;
                    out.push(item(ItemKind::Alias {
                        lhs,
                        rhs,
                        span: at.to(self.prev_span()),
                    }));
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.expect_sym(";")?;
            }
            "generate" => {
                self.pos += 1;
                while !self.is_kw("endgenerate") {
                    if self.peek().is_none() {
                        return outside("syntax: missing endgenerate");
                    }
                    self.parse_item(out, fns, params, false)?;
                }
                self.pos += 1;
            }
            "function" => {
                self.pos += 1;
                let f = self.parse_function(t.span)?;
                fns.push(Arc::new(f));
            }
            "for" => {
                let at = t.span;
                self.pos += 1;
                self.expect_sym("(")?;
                if self.is_kw("genvar") {
                    return outside("genvar declared in a for statement");
                }
                let idx = self.ident()?;
                self.expect_sym("=")?;
                let init = self.expr()?;
                self.expect_sym(";")?;
                let cond = self.expr()?;
                self.expect_sym(";")?;
                let idx2 = self.ident()?;
                if idx2.text != idx.text {
                    return outside("generate for with a different step variable");
                }
                self.expect_sym("=")?;
                let step = self.expr()?;
                self.expect_sym(")")?;
                let block = self.parse_gen_block(fns, params)?;
                out.push(item(ItemKind::Family {
                    index: name(&idx.text),
                    init,
                    cond,
                    step,
                    block,
                    span: at.to(self.prev_span()),
                }));
            }
            "if" => {
                let at = t.span;
                let (cond, then, otherwise) = self.parse_gen_if(fns, params)?;
                out.push(item(ItemKind::Choice {
                    cond,
                    then,
                    otherwise,
                    span: at.to(self.prev_span()),
                }));
            }
            "case" => {
                let at = t.span;
                self.pos += 1;
                self.expect_sym("(")?;
                let sel = self.expr()?;
                self.expect_sym(")")?;
                let mut arms = Vec::new();
                while !self.is_kw("endcase") {
                    if self.peek().is_none() {
                        return outside("syntax: missing endcase");
                    }
                    let labels = if self.eat_kw("default") {
                        None
                    } else {
                        let mut v = vec![self.expr()?];
                        while self.eat_sym(",") {
                            v.push(self.expr()?);
                        }
                        Some(v)
                    };
                    self.expect_sym(":")?;
                    let block = self.parse_gen_block(fns, params)?;
                    arms.push((labels, block));
                }
                self.pos += 1;
                out.push(item(ItemKind::Case {
                    sel,
                    arms,
                    span: at.to(self.prev_span()),
                }));
            }
            "always" | "initial" | "always_comb" | "always_ff" | "always_latch" => {
                let kind = if t.text == "initial" {
                    "AST_INITIAL"
                } else {
                    "AST_ALWAYS"
                };
                let at = t.span;
                self.pos += 1;
                self.skip_statement()?;
                if !self.in_blackbox {
                    // Yosys locates an `initial` node as the empty range after its keyword.
                    let span = if kind == "AST_INITIAL" {
                        Span {
                            l1: at.l1,
                            c1: at.c2,
                            l2: at.l2,
                            c2: at.c2,
                            file: at.file,
                        }
                    } else {
                        at.to(self.prev_span())
                    };
                    self.diags.push(Diag::Behavioral { kind, span });
                }
                return outside(format!("behavioural `{}` block", t.text));
            }
            "specify" | "specparam" => return outside(format!("`{}`", t.text)),
            "task" => return outside("task"),
            "defparam" => return outside("defparam"),
            "reg" | "integer" | "real" | "logic" | "bit" | "int" | "tri" | "supply0"
            | "supply1" | "input" | "output" | "inout" => {
                return outside(format!("module item `{}`", t.text));
            }
            "module" | "endmodule" | "begin" | "end" | "else" | "endcase" | "endfunction" => {
                return outside(format!("syntax: unexpected `{}`", t.text));
            }
            _ => {
                self.parse_instances(out)?;
            }
        }
        Ok(())
    }

    fn parse_instances(&mut self, out: &mut Vec<Item>) -> R<()> {
        let module_tok = self.ident()?;
        let mut bindings = Vec::new();
        if self.eat_sym("#") {
            self.expect_sym("(")?;
            if !self.is_sym(")") {
                loop {
                    if !self.is_sym(".") {
                        return outside("positional parameter override");
                    }
                    self.pos += 1;
                    let n = self.ident()?;
                    self.expect_sym("(")?;
                    let e = self.expr()?;
                    self.expect_sym(")")?;
                    bindings.push((name(&n.text), e));
                    if !self.eat_sym(",") {
                        break;
                    }
                }
            }
            self.expect_sym(")")?;
        }
        loop {
            let inst = self.ident()?;
            if self.is_sym("[") {
                return outside("instance array");
            }
            self.expect_sym("(")?;
            let mut conns = Vec::new();
            if !self.is_sym(")") {
                loop {
                    if !self.is_sym(".") {
                        return outside("positional port connection");
                    }
                    self.pos += 1;
                    let n = self.ident()?;
                    self.expect_sym("(")?;
                    let e = if self.is_sym(")") {
                        None
                    } else {
                        Some(self.expr()?)
                    };
                    self.expect_sym(")")?;
                    conns.push((name(&n.text), e));
                    if !self.eat_sym(",") {
                        break;
                    }
                }
            }
            let close = self.expect_sym(")")?;
            out.push(Item {
                kind: ItemKind::Place(Place {
                    name: name(&inst.text),
                    module: name(&module_tok.text),
                    bindings: bindings.clone(),
                    conns,
                    span: inst.span.to(close.span),
                    module_span: module_tok.span,
                }),
                reads: BTreeSet::new(),
                deps: BTreeSet::new(),
                path: Arc::from([]),
            });
            if !self.eat_sym(",") {
                break;
            }
        }
        self.expect_sym(";")?;
        Ok(())
    }

    fn parse_gen_if(
        &mut self,
        fns: &mut Vec<Arc<FnDef>>,
        params: &mut Vec<ParamDecl>,
    ) -> R<(Expr, Block, Option<Block>)> {
        self.expect_kw("if")?;
        self.expect_sym("(")?;
        let cond = self.expr()?;
        self.expect_sym(")")?;
        let then = self.parse_gen_block(fns, params)?;
        let otherwise = if self.eat_kw("else") {
            Some(self.parse_gen_block(fns, params)?)
        } else {
            None
        };
        Ok((cond, then, otherwise))
    }

    /// A generate body: `begin [: label] items end`, or one item wrapped in an unnamed block.
    fn parse_gen_block(
        &mut self,
        fns: &mut Vec<Arc<FnDef>>,
        params: &mut Vec<ParamDecl>,
    ) -> R<Block> {
        let mut items = Vec::new();
        if self.eat_kw("begin") {
            let label = if self.eat_sym(":") {
                Some(name(&self.ident()?.text))
            } else {
                None
            };
            while !self.is_kw("end") {
                if self.peek().is_none() {
                    return outside("syntax: missing end");
                }
                self.parse_item(&mut items, fns, params, false)?;
            }
            self.pos += 1;
            return Ok(Block { name: label, items });
        }
        self.parse_item(&mut items, fns, params, false)?;
        Ok(Block { name: None, items })
    }

    /// Skip one behavioural statement (for the error location of an `always`/`initial`).
    fn skip_statement(&mut self) -> R<()> {
        if self.is_sym("@") || self.is_sym("#") {
            self.pos += 1;
            if self.eat_sym("(") {
                let mut depth = 1;
                while depth > 0 {
                    let Some(t) = self.peek() else {
                        return outside("syntax: unterminated event control");
                    };
                    if t.kind == TK::Sym && t.text == "(" {
                        depth += 1;
                    }
                    if t.kind == TK::Sym && t.text == ")" {
                        depth -= 1;
                    }
                    self.pos += 1;
                }
            } else {
                self.pos += 1;
            }
        }
        if self.eat_kw("begin") {
            let mut depth = 1;
            while depth > 0 {
                let Some(t) = self.peek() else {
                    return outside("syntax: unterminated begin");
                };
                if t.kind == TK::Ident && t.text == "begin" {
                    depth += 1;
                }
                if t.kind == TK::Ident && t.text == "end" {
                    depth -= 1;
                }
                self.pos += 1;
            }
            return Ok(());
        }
        if self.is_kw("case") || self.is_kw("casez") || self.is_kw("casex") {
            while !self.is_kw("endcase") {
                if self.peek().is_none() {
                    return outside("syntax: unterminated case");
                }
                self.pos += 1;
            }
            self.pos += 1;
            return Ok(());
        }
        if self.eat_kw("if") {
            self.expect_sym("(")?;
            let mut depth = 1;
            while depth > 0 {
                let Some(t) = self.peek() else {
                    return outside("syntax: unterminated if");
                };
                if t.kind == TK::Sym && t.text == "(" {
                    depth += 1;
                }
                if t.kind == TK::Sym && t.text == ")" {
                    depth -= 1;
                }
                self.pos += 1;
            }
            self.skip_statement()?;
            if self.eat_kw("else") {
                self.skip_statement()?;
            }
            return Ok(());
        }
        while !self.is_sym(";") {
            if self.peek().is_none() {
                return outside("syntax: unterminated statement");
            }
            self.pos += 1;
        }
        self.pos += 1;
        Ok(())
    }

    // ---- functions -----------------------------------------------------------------------

    fn parse_function(&mut self, span: Span) -> R<FnDef> {
        if self.is_kw("automatic") {
            return outside("automatic function");
        }
        let ret = self.parse_type_opt()?;
        let n = self.ident()?;
        let mut args = Vec::new();
        let mut locals = Vec::new();
        if self.eat_sym("(") {
            // ANSI-style arguments
            loop {
                self.expect_kw("input")?;
                let ty = self.parse_type_opt()?;
                loop {
                    let a = self.ident()?;
                    args.push((name(&a.text), ty.clone()));
                    if self.is_sym(",") && !self.is_kw_at(1, "input") {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                if !self.eat_sym(",") {
                    break;
                }
            }
            self.expect_sym(")")?;
        }
        self.expect_sym(";")?;
        // declarations
        loop {
            if self.eat_kw("input") {
                let ty = self.parse_type_opt()?;
                loop {
                    let a = self.ident()?;
                    args.push((name(&a.text), ty.clone()));
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.expect_sym(";")?;
            } else if self.is_kw("integer") || self.is_kw("reg") {
                let is_reg = self.is_kw("reg");
                self.pos += 1;
                let mut ty = if is_reg {
                    self.parse_type_opt()?
                } else {
                    DeclType {
                        integer: true,
                        signed: true,
                        range: None,
                    }
                };
                if is_reg && ty.range.is_none() && !ty.signed {
                    ty.integer = false;
                }
                loop {
                    let a = self.ident()?;
                    if self.is_sym("[") {
                        return outside("array variable in a function");
                    }
                    locals.push((name(&a.text), ty.clone()));
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.expect_sym(";")?;
            } else {
                break;
            }
        }
        let body = self.parse_stmt(&mut locals)?;
        self.expect_kw("endfunction")?;
        Ok(FnDef {
            name: name(&n.text),
            ret,
            args,
            locals,
            body,
            span: span.to(self.prev_span()),
        })
    }

    fn parse_stmt(&mut self, locals: &mut Vec<(Name, DeclType)>) -> R<Stmt> {
        let Some(t) = self.peek() else {
            return outside("syntax: unexpected end of file");
        };
        if t.kind == TK::Sym && t.text == ";" {
            self.pos += 1;
            return Ok(Stmt::Empty);
        }
        if t.kind == TK::Ident {
            match t.text.as_str() {
                "begin" => {
                    self.pos += 1;
                    if self.eat_sym(":") {
                        self.ident()?;
                    }
                    let mut v = Vec::new();
                    loop {
                        if self.is_kw("integer") || self.is_kw("reg") {
                            // declarations inside the block
                            let is_reg = self.is_kw("reg");
                            self.pos += 1;
                            let ty = if is_reg {
                                self.parse_type_opt()?
                            } else {
                                DeclType {
                                    integer: true,
                                    signed: true,
                                    range: None,
                                }
                            };
                            loop {
                                let a = self.ident()?;
                                locals.push((name(&a.text), ty.clone()));
                                if !self.eat_sym(",") {
                                    break;
                                }
                            }
                            self.expect_sym(";")?;
                            continue;
                        }
                        if self.is_kw("end") {
                            break;
                        }
                        if self.peek().is_none() {
                            return outside("syntax: missing end");
                        }
                        v.push(self.parse_stmt(locals)?);
                    }
                    self.pos += 1;
                    return Ok(Stmt::Block(v));
                }
                "if" => {
                    self.pos += 1;
                    self.expect_sym("(")?;
                    let c = self.expr()?;
                    self.expect_sym(")")?;
                    let a = self.parse_stmt(locals)?;
                    let b = if self.eat_kw("else") {
                        Some(Box::new(self.parse_stmt(locals)?))
                    } else {
                        None
                    };
                    return Ok(Stmt::If(c, Box::new(a), b));
                }
                "for" => {
                    self.pos += 1;
                    self.expect_sym("(")?;
                    let init = self.parse_assign_stmt()?;
                    self.expect_sym(";")?;
                    let cond = self.expr()?;
                    self.expect_sym(";")?;
                    let step = self.parse_assign_stmt()?;
                    self.expect_sym(")")?;
                    let body = self.parse_stmt(locals)?;
                    return Ok(Stmt::For(
                        Box::new(init),
                        cond,
                        Box::new(step),
                        Box::new(body),
                    ));
                }
                "while" => {
                    self.pos += 1;
                    self.expect_sym("(")?;
                    let c = self.expr()?;
                    self.expect_sym(")")?;
                    let body = self.parse_stmt(locals)?;
                    return Ok(Stmt::While(c, Box::new(body)));
                }
                "case" | "casez" | "casex" | "repeat" | "forever" | "return" | "disable" => {
                    return outside(format!("function statement `{}`", t.text));
                }
                _ => {}
            }
        }
        let s = self.parse_assign_stmt()?;
        self.expect_sym(";")?;
        Ok(s)
    }

    fn parse_assign_stmt(&mut self) -> R<Stmt> {
        let n = self.ident()?;
        let select = if self.eat_sym("[") {
            let a = self.expr()?;
            let sel = if self.eat_sym("+:") {
                Select::Plus(a, self.expr()?)
            } else if self.eat_sym(":") {
                Select::Part(a, self.expr()?)
            } else {
                Select::Bit(a)
            };
            self.expect_sym("]")?;
            Some(sel)
        } else {
            None
        };
        self.expect_sym("=")?;
        let rhs = self.expr()?;
        Ok(Stmt::Assign(
            LValue {
                name: name(&n.text),
                select,
            },
            rhs,
        ))
    }

    // ---- expressions ---------------------------------------------------------------------

    pub fn expr(&mut self) -> R<Expr> {
        let c = self.binary(0)?;
        if self.eat_sym("?") {
            let a = self.expr()?;
            self.expect_sym(":")?;
            let b = self.expr()?;
            return Ok(Expr::Cond(Box::new(c), Box::new(a), Box::new(b)));
        }
        Ok(c)
    }

    fn bin_op(&self) -> Option<(BinOp, u8)> {
        let t = self.peek()?;
        if t.kind != TK::Sym {
            return None;
        }
        Some(match t.text.as_str() {
            "||" => (BinOp::LogOr, 1),
            "&&" => (BinOp::LogAnd, 2),
            "|" => (BinOp::Or, 3),
            "^" => (BinOp::Xor, 4),
            "&" => (BinOp::And, 5),
            "==" => (BinOp::Eq, 6),
            "!=" => (BinOp::Ne, 6),
            "<" => (BinOp::Lt, 7),
            ">" => (BinOp::Gt, 7),
            "<=" => (BinOp::Le, 7),
            ">=" => (BinOp::Ge, 7),
            "<<" => (BinOp::Shl, 8),
            ">>" => (BinOp::Shr, 8),
            "+" => (BinOp::Add, 9),
            "-" => (BinOp::Sub, 9),
            "*" => (BinOp::Mul, 10),
            "/" => (BinOp::Div, 10),
            "%" => (BinOp::Mod, 10),
            _ => return None,
        })
    }

    fn binary(&mut self, min: u8) -> R<Expr> {
        let mut lhs = self.unary()?;
        while let Some((op, prec)) = self.bin_op() {
            if prec < min.max(1) {
                break;
            }
            self.pos += 1;
            let rhs = self.binary(prec + 1)?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> R<Expr> {
        let Some(t) = self.peek() else {
            return outside("syntax: unexpected end of file");
        };
        if t.kind == TK::Sym {
            let op = match t.text.as_str() {
                "-" => Some(UnOp::Neg),
                "+" => Some(UnOp::Plus),
                "~" => Some(UnOp::Not),
                "!" => Some(UnOp::LogNot),
                "&" => Some(UnOp::RedAnd),
                "|" => Some(UnOp::RedOr),
                "^" => Some(UnOp::RedXor),
                "~&" | "~|" | "~^" | "^~" => return outside("reduction XNOR/NAND/NOR"),
                _ => None,
            };
            if let Some(op) = op {
                self.pos += 1;
                let e = self.unary()?;
                return Ok(Expr::Unary(op, Box::new(e)));
            }
        }
        self.primary()
    }

    fn primary(&mut self) -> R<Expr> {
        let Some(t) = self.peek() else {
            return outside("syntax: unexpected end of file");
        };
        match t.kind {
            TK::Num => {
                self.pos += 1;
                Ok(Expr::Num(parse_literal(&t.text)?))
            }
            TK::Str => {
                self.pos += 1;
                Ok(Expr::Str(t.text.clone()))
            }
            TK::Ident => {
                if is_reserved(&t.text) {
                    return outside(format!("syntax: unexpected keyword `{}`", t.text));
                }
                if t.text.starts_with('$') {
                    return outside(format!("system function `{}`", t.text));
                }
                self.pos += 1;
                if self.is_sym("(") {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if !self.is_sym(")") {
                        loop {
                            args.push(self.expr()?);
                            if !self.eat_sym(",") {
                                break;
                            }
                        }
                    }
                    self.expect_sym(")")?;
                    return Ok(Expr::Call(name(&t.text), args));
                }
                let mut e = Expr::Ident(name(&t.text));
                while self.is_sym("[") {
                    self.pos += 1;
                    let a = self.expr()?;
                    if self.eat_sym("+:") {
                        let w = self.expr()?;
                        e = Expr::PlusPart(Box::new(e), Box::new(a), Box::new(w));
                    } else if self.is_sym("-:") {
                        return outside("`-:` part select");
                    } else if self.eat_sym(":") {
                        let b = self.expr()?;
                        e = Expr::Part(Box::new(e), Box::new(a), Box::new(b));
                    } else {
                        e = Expr::Index(Box::new(e), Box::new(a));
                    }
                    self.expect_sym("]")?;
                }
                Ok(e)
            }
            TK::Sym => match t.text.as_str() {
                "(" => {
                    self.pos += 1;
                    let e = self.expr()?;
                    self.expect_sym(")")?;
                    Ok(e)
                }
                "{" => {
                    self.pos += 1;
                    let mut parts = Vec::new();
                    loop {
                        parts.push(self.expr()?);
                        if self.is_sym("{") {
                            return outside("replication");
                        }
                        if !self.eat_sym(",") {
                            break;
                        }
                    }
                    self.expect_sym("}")?;
                    Ok(Expr::Concat(parts))
                }
                other => outside(format!("syntax: unexpected `{other}`")),
            },
        }
    }
}

fn is_reserved(s: &str) -> bool {
    matches!(
        s,
        "module"
            | "endmodule"
            | "begin"
            | "end"
            | "if"
            | "else"
            | "for"
            | "while"
            | "case"
            | "endcase"
            | "function"
            | "endfunction"
            | "generate"
            | "endgenerate"
            | "assign"
            | "input"
            | "output"
            | "inout"
            | "wire"
            | "reg"
            | "integer"
            | "localparam"
            | "parameter"
            | "genvar"
            | "default"
            | "always"
            | "initial"
    )
}

/// A Verilog number token as a [`Lit`]. `x`/`z` digits are outside the subset.
pub fn parse_literal(text: &str) -> R<Lit> {
    let t: String = text.chars().filter(|c| *c != '_').collect();
    let Some(q) = t.find('\'') else {
        let v: u128 = t
            .parse()
            .map_err(|_| format!("number `{text}` out of range"))?;
        return Ok(Lit {
            width: None,
            signed: true,
            bits: significant_bits(v),
        });
    };
    let width = if q == 0 {
        None
    } else {
        Some(
            t[..q]
                .parse::<u32>()
                .map_err(|_| format!("bad width in `{text}`"))?,
        )
    };
    let mut rest = &t[q + 1..];
    let mut signed = false;
    if rest.starts_with(['s', 'S']) {
        signed = true;
        rest = &rest[1..];
    }
    let base = rest
        .chars()
        .next()
        .ok_or("empty literal")?
        .to_ascii_lowercase();
    let digits = &rest[1..];
    if digits
        .chars()
        .any(|c| matches!(c, 'x' | 'X' | 'z' | 'Z' | '?'))
    {
        return outside(format!("x/z literal `{text}`"));
    }
    let radix = match base {
        'b' => 2,
        'o' => 8,
        'd' => 10,
        'h' => 16,
        _ => return outside(format!("literal base in `{text}`")),
    };
    let mut bits: Vec<bool> = Vec::new();
    if radix == 10 {
        let v: u128 = digits
            .parse()
            .map_err(|_| format!("number `{text}` out of range"))?;
        bits = significant_bits(v);
    } else {
        let per = match radix {
            2 => 1,
            8 => 3,
            _ => 4,
        };
        for c in digits.chars().rev() {
            let d = c
                .to_digit(radix)
                .ok_or_else(|| format!("bad digit in `{text}`"))?;
            for k in 0..per {
                bits.push((d >> k) & 1 == 1);
            }
        }
    }
    if let Some(w) = width {
        bits.truncate(w as usize);
    }
    while bits.last() == Some(&false) {
        bits.pop();
    }
    Ok(Lit {
        width,
        signed,
        bits,
    })
}

fn significant_bits(v: u128) -> Vec<bool> {
    (0..u128::BITS - v.leading_zeros())
        .map(|i| (v >> i) & 1 == 1)
        .collect()
}

#[cfg(test)]
mod literal_tests {
    use super::parse_literal;
    use crate::veval::Val;

    #[test]
    fn significant_bits_preserve_literal_width_sign_and_value() {
        for (text, width, signed, storage, expected) in [
            ("0", 32, true, 0, 0),
            ("4", 32, true, 3, 4),
            ("4294967296", 33, true, 33, 1u128 << 32),
            ("'h0004", 32, false, 3, 4),
            ("8'shfd", 8, true, 8, 253),
            ("2'hf", 2, false, 2, 3),
            ("2'hc", 2, false, 0, 0),
            ("160'h4", 160, false, 3, 4),
            ("0'b1", 0, false, 0, 0),
        ] {
            let literal = parse_literal(text).unwrap();
            let value = Val::from_lit(&literal);
            assert_eq!((value.w, value.s), (width, signed), "{text}");
            for bit in 0..width {
                assert_eq!(
                    value.bit(bit),
                    bit < 128 && expected >> bit & 1 == 1,
                    "{text}"
                );
            }
            assert_eq!(literal.bits.len(), storage, "{text}");
        }
    }
}
