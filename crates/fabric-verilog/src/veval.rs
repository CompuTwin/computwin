//! Concrete evaluation of constant expressions and constant functions (RT-ARCH-814 step 2).
//!
//! Verilog integer semantics as the corpus relies on them: widths and signs are determined by the
//! standard context rules, `integer` is signed 32-bit, parameters keep the width and sign of
//! their value (or of their declared range), division truncates toward zero and `%` takes the
//! sign of the dividend. Constant functions are interpreted per call and memoized by (function,
//! arguments) for one module binding.
use crate::terms::*;
use std::{borrow::Cow, collections::HashMap};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Bits {
    N(u128),
    W(Vec<bool>),
}

/// Declared bit index bounds `[msb:lsb]` of a vector (`msb >= lsb` descending, `msb < lsb` ascending).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BitRange {
    pub msb: i64,
    pub lsb: i64,
}

impl BitRange {
    pub fn default_for(w: u32) -> Self {
        Self {
            msb: i64::from(w) - 1,
            lsb: 0,
        }
    }

    pub fn upto(self) -> bool {
        self.msb < self.lsb
    }

    pub fn min_idx(self) -> i64 {
        self.msb.min(self.lsb)
    }

    pub fn max_idx(self) -> i64 {
        self.msb.max(self.lsb)
    }

    pub fn width(self) -> Res<u32> {
        u32::try_from(self.msb.abs_diff(self.lsb))
            .ok()
            .and_then(|d| d.checked_add(1))
            .ok_or_else(|| EvErr::Out("vector range too wide".into()))
    }

    /// Map a single bit index `idx` to its 0-based LSB-first position in `0..width`.
    pub fn bit_pos(self, idx: i64) -> Option<i64> {
        if idx < self.min_idx() || idx > self.max_idx() {
            return None;
        }
        Some(if self.upto() {
            self.max_idx() - idx
        } else {
            idx - self.min_idx()
        })
    }

    /// Map a part-select `[a:b]` to `(lsb_pos, width)` in 0-based LSB-first bit positions.
    pub fn part_span(self, a: i64, b: i64) -> Res<(i64, u32)> {
        let (lo, hi) = if self.upto() {
            if a > b {
                return out("descending part select");
            }
            (a, b)
        } else {
            if a < b {
                return out("descending part select");
            }
            (b, a)
        };
        let n = u32::try_from(hi.abs_diff(lo))
            .ok()
            .and_then(|d| d.checked_add(1))
            .ok_or_else(|| EvErr::Out("part select too wide".into()))?;
        self.span_bounds(lo, hi, n)
    }

    /// Map an indexed part-select `[base +: width]` to `(lsb_pos, width)` in 0-based LSB-first bit positions.
    pub fn plus_span(self, base: i64, width: i64) -> Res<(i64, u32)> {
        let n = u32::try_from(width)
            .ok()
            .filter(|&n| n > 0)
            .ok_or_else(|| EvErr::Out("non-positive indexed part-select width".into()))?;
        let hi = base
            .checked_add(i64::from(n) - 1)
            .ok_or_else(|| EvErr::Out("indexed part-select overflow".into()))?;
        self.span_bounds(base, hi, n)
    }

    fn span_bounds(self, lo: i64, hi: i64, n: u32) -> Res<(i64, u32)> {
        if lo < self.min_idx() || hi > self.max_idx() {
            return out("select out of range");
        }
        let pos = if self.upto() {
            self.max_idx() - hi
        } else {
            lo - self.min_idx()
        };
        Ok((pos, n))
    }
}

/// A sized value: width, sign, string flag, optional declared bit range and bits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Val {
    pub w: u32,
    pub s: bool,
    pub st: bool,
    pub range: Option<BitRange>,
    pub b: Bits,
}

#[derive(Debug, Clone)]
pub enum EvErr {
    /// Not reproduced natively; the design takes the Yosys path.
    Out(String),
}
pub type Res<T> = Result<T, EvErr>;
pub fn out<T>(s: impl Into<String>) -> Res<T> {
    Err(EvErr::Out(s.into()))
}

fn mask(w: u32) -> u128 {
    if w >= 128 {
        u128::MAX
    } else {
        (1u128 << w) - 1
    }
}

impl Lit {
    fn value_width(&self) -> u32 {
        self.width.unwrap_or((self.bits.len() as u32).max(32))
    }
}

impl Val {
    fn n(w: u32, s: bool, v: u128) -> Val {
        Val {
            w,
            s,
            st: false,
            range: None,
            b: Bits::N(v & mask(w)),
        }
    }
    pub fn int(w: u32, s: bool, v: i128) -> Val {
        if w <= 128 {
            Self::n(w, s, v as u128)
        } else {
            let bits = (0..w)
                .map(|i| if i < 128 { (v >> i) & 1 == 1 } else { v < 0 })
                .collect();
            Val {
                w,
                s,
                st: false,
                range: None,
                b: Bits::W(bits),
            }
        }
    }
    pub fn from_bits(w: u32, s: bool, bits: Vec<bool>) -> Val {
        Self::sized_bits(w, s, Cow::Owned(bits))
    }
    fn sized_bits(w: u32, s: bool, bits: Cow<'_, [bool]>) -> Val {
        let b = if w <= 128 {
            let mut value = 0u128;
            for (i, &bit) in bits.iter().take(w as usize).enumerate() {
                value |= u128::from(bit) << i;
            }
            Bits::N(value)
        } else {
            let mut bits = bits.into_owned();
            bits.resize(w as usize, false);
            Bits::W(bits)
        };
        Val {
            w,
            s,
            st: false,
            range: None,
            b,
        }
    }
    pub fn from_lit(l: &Lit) -> Val {
        Self::sized_bits(l.value_width(), l.signed, Cow::Borrowed(&l.bits))
    }
    pub fn string(text: &str) -> Val {
        let mut bits = Vec::new();
        for byte in text.bytes().rev() {
            for k in 0..8 {
                bits.push((byte >> k) & 1 == 1);
            }
        }
        let w = bits.len() as u32;
        let mut v = Val::from_bits(w.max(1), false, bits);
        if w == 0 {
            v.w = 0;
            v.b = Bits::N(0);
        }
        v.st = true;
        v
    }
    pub fn bit(&self, i: u32) -> bool {
        if i >= self.w {
            return false;
        }
        match &self.b {
            Bits::N(v) => (v >> i) & 1 == 1,
            Bits::W(b) => b[i as usize],
        }
    }
    pub fn bits(&self) -> Vec<bool> {
        (0..self.w).map(|i| self.bit(i)).collect()
    }
    pub fn is_true(&self) -> bool {
        match &self.b {
            Bits::N(v) => *v != 0,
            Bits::W(b) => b.iter().any(|x| *x),
        }
    }
    /// The value as a signed integer (sign-extended when the value is signed).
    pub fn as_int(&self) -> Res<i128> {
        match &self.b {
            Bits::N(v) => {
                if self.s && self.w > 0 && self.w <= 128 && (v >> (self.w - 1)) & 1 == 1 {
                    Ok((*v | !mask(self.w)) as i128)
                } else {
                    i128::try_from(*v).or_else(|_| out("wide value used as an integer"))
                }
            }
            Bits::W(b) => {
                if self.s && b.last().copied().unwrap_or(false) {
                    if b[127..].iter().all(|x| *x) {
                        return Ok(self.resize(128, false).as_u128() as i128);
                    }
                    return out("wide value used as an integer");
                }
                if b[128..].iter().any(|x| *x) || b[127] {
                    return out("wide value used as an integer");
                }
                Ok(self.resize(128, false).as_u128() as i128)
            }
        }
    }
    pub fn as_i64(&self) -> Res<i64> {
        let v = self.as_int()?;
        i64::try_from(v).or_else(|_| out("integer out of range"))
    }
    pub fn bit_range(&self) -> BitRange {
        self.range.unwrap_or_else(|| BitRange::default_for(self.w))
    }
    pub fn select_bit(&self, idx: i64) -> Res<Val> {
        if self.w == 0 {
            return out("select out of range");
        }
        let pos = self
            .bit_range()
            .bit_pos(idx)
            .ok_or_else(|| EvErr::Out("select out of range".into()))?;
        Ok(self.slice(pos, 1))
    }
    pub fn select_part(&self, a: i64, b: i64) -> Res<Val> {
        if self.w == 0 {
            return out("select out of range");
        }
        let (pos, n) = self.bit_range().part_span(a, b)?;
        Ok(self.slice(pos, n))
    }
    pub fn select_plus(&self, base: i64, width: i64) -> Res<Val> {
        if self.w == 0 {
            return out("select out of range");
        }
        let (pos, n) = self.bit_range().plus_span(base, width)?;
        Ok(self.slice(pos, n))
    }
    /// Truncate or extend to `w`; extension copies the sign bit when `ext_signed` and the value
    /// is signed. The result keeps the value's sign.
    pub fn resize(&self, w: u32, ext_signed: bool) -> Val {
        if w == self.w {
            return self.clone();
        }
        let fill = ext_signed && self.s && self.w > 0 && self.bit(self.w - 1);
        let mut v = match &self.b {
            Bits::N(x) if w <= 128 => {
                let mut x = *x & mask(self.w.min(w));
                if w > self.w && fill {
                    x |= mask(w) & !mask(self.w);
                }
                Val {
                    w,
                    s: self.s,
                    st: self.st,
                    range: None,
                    b: Bits::N(x),
                }
            }
            _ => {
                let mut bits: Vec<bool> = (0..w)
                    .map(|i| if i < self.w { self.bit(i) } else { fill })
                    .collect();
                bits.truncate(w as usize);
                let mut r = Val::from_bits(w, self.s, bits);
                r.st = self.st;
                r
            }
        };
        v.s = self.s;
        v
    }
    pub fn slice(&self, lo: i64, w: u32) -> Val {
        let bits: Vec<bool> = (0..w)
            .map(|i| {
                let p = lo + i as i64;
                p >= 0 && p < self.w as i64 && self.bit(p as u32)
            })
            .collect();
        Val::from_bits(w, false, bits)
    }
    pub fn set_slice(&mut self, lo: i64, w: u32, src: &Val) {
        match &mut self.b {
            Bits::N(x) => {
                for i in 0..w {
                    let p = lo + i as i64;
                    if p >= 0 && (p as u32) < self.w {
                        let on = src.bit(i);
                        if on {
                            *x |= 1u128 << p;
                        } else {
                            *x &= !(1u128 << p);
                        }
                    }
                }
            }
            Bits::W(b) => {
                for i in 0..w {
                    let p = lo + i as i64;
                    if p >= 0 && (p as usize) < b.len() {
                        b[p as usize] = src.bit(i);
                    }
                }
            }
        }
    }
    /// Text of a string value (NUL bytes dropped).
    pub fn text(&self) -> String {
        let mut bytes = Vec::new();
        let mut i = self.w;
        while i >= 8 {
            let mut byte = 0u8;
            for k in 0..8 {
                if self.bit(i - 8 + k) {
                    byte |= 1 << k;
                }
            }
            if byte != 0 {
                bytes.push(byte);
            }
            i -= 8;
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Where names resolve for one expression evaluation.
const STEP_BUDGET: u64 = 400_000_000;

/// Evaluate expressions against a scope. Local function variables shadow the scope.
pub struct Evaluator<'a> {
    pub scope: &'a mut dyn ScopeMut,
    pub locals: Vec<HashMap<Name, Val>>,
    pub steps: u64,
}

pub trait ScopeMut {
    fn lookup(&self, name: &str) -> Option<Val>;
    /// A borrowed value, for selects that must not clone a wide constant.
    fn lookup_ref(&self, name: &str) -> Option<&Val>;
    fn function(&self, name: &str) -> Option<std::sync::Arc<FnDef>>;
    fn memo_get(&self, key: &(Name, Vec<Val>)) -> Option<Val>;
    fn memo_put(&mut self, key: (Name, Vec<Val>), v: Val);
    /// The module-level scope a function body sees (no generate frames).
    fn lookup_module(&self, name: &str) -> Option<Val>;
}

impl<'a> Evaluator<'a> {
    pub fn new(scope: &'a mut dyn ScopeMut) -> Self {
        Self {
            scope,
            locals: Vec::new(),
            steps: 0,
        }
    }

    fn local(&self, name: &str) -> Option<&Val> {
        self.locals.last().and_then(|m| m.get(name))
    }

    fn find(&self, name: &str) -> Option<Cow<'_, Val>> {
        if let Some(v) = self.local(name) {
            return Some(Cow::Borrowed(v));
        }
        if self.locals.is_empty() {
            self.scope
                .lookup_ref(name)
                .map(Cow::Borrowed)
                .or_else(|| self.scope.lookup(name).map(Cow::Owned))
        } else {
            self.scope.lookup_module(name).map(Cow::Owned)
        }
    }

    /// Self-determined width and sign.
    pub fn self_type(&mut self, e: &Expr) -> Res<(u32, bool)> {
        Ok(match e {
            Expr::Num(l) => (l.value_width(), l.signed),
            Expr::Str(s) => ((s.len() as u32 * 8).max(8), false),
            Expr::Ident(n) => match self.find(n) {
                Some(v) => (v.w, v.s),
                None => return out(format!("unresolved name `{n}`")),
            },
            Expr::Index(..) => (1, false),
            Expr::Part(_, a, b) => {
                let (a, b) = (self.eval_self(a)?.as_i64()?, self.eval_self(b)?.as_i64()?);
                let w = u32::try_from(a.abs_diff(b))
                    .ok()
                    .and_then(|d| d.checked_add(1))
                    .ok_or_else(|| EvErr::Out("part select too wide".into()))?;
                (w, false)
            }
            Expr::PlusPart(_, _, w) => {
                let width = self.eval_self(w)?.as_i64()?;
                let n = u32::try_from(width)
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or_else(|| EvErr::Out("non-positive indexed part-select width".into()))?;
                (n, false)
            }
            Expr::Concat(parts) => {
                let mut w: u32 = 0;
                for p in parts {
                    w = w
                        .checked_add(self.self_type(p)?.0)
                        .ok_or_else(|| EvErr::Out("concatenation too wide".into()))?;
                }
                (w, false)
            }
            Expr::Unary(op, a) => match op {
                UnOp::LogNot | UnOp::RedAnd | UnOp::RedOr | UnOp::RedXor => (1, false),
                _ => self.self_type(a)?,
            },
            Expr::Binary(op, a, b) => match op {
                BinOp::Eq
                | BinOp::Ne
                | BinOp::Lt
                | BinOp::Gt
                | BinOp::Le
                | BinOp::Ge
                | BinOp::LogAnd
                | BinOp::LogOr => (1, false),
                BinOp::Shl | BinOp::Shr => self.self_type(a)?,
                _ => {
                    let (wa, sa) = self.self_type(a)?;
                    let (wb, sb) = self.self_type(b)?;
                    (wa.max(wb), sa && sb)
                }
            },
            Expr::Cond(_, a, b) => {
                let (wa, sa) = self.self_type(a)?;
                let (wb, sb) = self.self_type(b)?;
                (wa.max(wb), sa && sb)
            }
            Expr::Call(n, _) => {
                let Some(f) = self.scope.function(n) else {
                    return out(format!("unknown function `{n}`"));
                };
                let (w, s, _) = self.decl_type(&f.ret, true)?;
                (w, s)
            }
        })
    }

    /// Width, sign and optional explicit bit range of a declared type; a missing range is one bit
    /// (or 32 for `integer`).
    pub fn decl_type(
        &mut self,
        t: &DeclType,
        is_return: bool,
    ) -> Res<(u32, bool, Option<BitRange>)> {
        let _ = is_return;
        if t.integer {
            return Ok((32, true, None));
        }
        match &t.range {
            Some(r) => {
                let msb = self.eval_self(&r.msb)?.as_i64()?;
                let lsb = self.eval_self(&r.lsb)?.as_i64()?;
                let range = BitRange { msb, lsb };
                Ok((range.width()?, t.signed, Some(range)))
            }
            None => Ok((1, t.signed, None)),
        }
    }

    pub fn eval_self(&mut self, e: &Expr) -> Res<Val> {
        match e {
            Expr::Num(l) => return Ok(Val::from_lit(l)),
            Expr::Ident(name) => {
                return self
                    .find(name)
                    .map(Cow::into_owned)
                    .ok_or_else(|| EvErr::Out(format!("unresolved name `{name}`")))
            }
            Expr::Call(n, args) => return self.call(n, args),
            _ => {}
        }
        let (w, s) = self.self_type(e)?;
        self.eval(e, w, s)
    }

    /// Evaluate in a context of width `w` and sign `s`.
    pub fn eval(&mut self, e: &Expr, w: u32, s: bool) -> Res<Val> {
        match e {
            Expr::Num(l) => Ok(Val::from_lit(l).resize(w, s)),
            Expr::Str(t) => Ok(Val::string(t).resize(w.max(8), false)),
            Expr::Ident(n) => match self.find(n) {
                Some(v) => Ok(v.resize(w, s)),
                None => out(format!("unresolved name `{n}`")),
            },
            Expr::Index(base, i) => {
                let idx = self.eval_self(i)?.as_i64()?;
                let v = self.select_with(base, |b| b.select_bit(idx))?;
                Ok(v.resize(w, false))
            }
            Expr::Part(base, a, b) => {
                let a = self.eval_self(a)?.as_i64()?;
                let b = self.eval_self(b)?.as_i64()?;
                let v = self.select_with(base, |base_v| base_v.select_part(a, b))?;
                Ok(v.resize(w, false))
            }
            Expr::PlusPart(base, a, width) => {
                let base_idx = self.eval_self(a)?.as_i64()?;
                let n = self.eval_self(width)?.as_i64()?;
                let v = self.select_with(base, |base_v| base_v.select_plus(base_idx, n))?;
                Ok(v.resize(w, false))
            }
            Expr::Concat(parts) => {
                let mut bits: Vec<bool> = Vec::new();
                for p in parts.iter().rev() {
                    let v = self.eval_self(p)?;
                    bits.extend(v.bits());
                }
                let n = bits.len() as u32;
                Ok(Val::from_bits(n, false, bits).resize(w, false))
            }
            Expr::Unary(op, a) => match op {
                UnOp::LogNot => {
                    let v = self.eval_self(a)?;
                    Ok(Val::int(1, false, i128::from(!v.is_true())).resize(w, false))
                }
                UnOp::RedAnd | UnOp::RedOr | UnOp::RedXor => {
                    let v = self.eval_self(a)?;
                    let bits = v.bits();
                    let r = match op {
                        UnOp::RedAnd => bits.iter().all(|b| *b),
                        UnOp::RedOr => bits.iter().any(|b| *b),
                        _ => bits.iter().filter(|b| **b).count() % 2 == 1,
                    };
                    Ok(Val::int(1, false, i128::from(r)).resize(w, false))
                }
                UnOp::Plus => self.eval(a, w, s),
                UnOp::Neg | UnOp::Not => {
                    let v = self.eval(a, w, s)?;
                    if w > 128 {
                        return out("wide arithmetic");
                    }
                    let x = v.as_u128();
                    let r = if *op == UnOp::Neg {
                        x.wrapping_neg()
                    } else {
                        !x
                    };
                    Ok(Val::n(w, s, r))
                }
            },
            Expr::Binary(op, a, b) => self.binary(*op, a, b, w, s),
            Expr::Cond(c, a, b) => {
                let cv = self.eval_self(c)?;
                let chosen = if cv.is_true() { a } else { b };
                let mut v = self.eval(chosen, w, s)?;
                // A string stays a string through `?:`.
                let (sa, sb) = (self.is_string(a), self.is_string(b));
                v.st = if cv.is_true() { sa } else { sb };
                Ok(v)
            }
            Expr::Call(n, args) => {
                let v = self.call(n, args)?;
                Ok(v.resize(w, s))
            }
        }
    }

    fn is_string(&self, e: &Expr) -> bool {
        match e {
            Expr::Str(_) => true,
            Expr::Ident(n) => self.find(n).is_some_and(|v| v.st),
            Expr::Cond(_, a, b) => self.is_string(a) || self.is_string(b),
            _ => false,
        }
    }

    fn binary(&mut self, op: BinOp, a: &Expr, b: &Expr, w: u32, s: bool) -> Res<Val> {
        use BinOp::*;
        match op {
            LogAnd | LogOr => {
                let va = self.eval_self(a)?.is_true();
                let r = if op == LogAnd {
                    va && self.eval_self(b)?.is_true()
                } else {
                    va || self.eval_self(b)?.is_true()
                };
                Ok(Val::int(1, false, i128::from(r)).resize(w, false))
            }
            Eq | Ne | Lt | Gt | Le | Ge => {
                let (wa, sa) = self.self_type(a)?;
                let (wb, sb) = self.self_type(b)?;
                let (cw, cs) = (wa.max(wb), sa && sb);
                let va = self.eval(a, cw, cs)?;
                let vb = self.eval(b, cw, cs)?;
                let r = if cw > 128 {
                    if !matches!(op, Eq | Ne) {
                        return out("wide comparison");
                    }
                    (va.bits() == vb.bits()) == (op == Eq)
                } else {
                    let (x, y) = (va.as_u128(), vb.as_u128());
                    match op {
                        Eq => x == y,
                        Ne => x != y,
                        Lt | Gt | Le | Ge if !cs => match op {
                            Lt => x < y,
                            Gt => x > y,
                            Le => x <= y,
                            _ => x >= y,
                        },
                        _ => {
                            let (sx, sy) = (va.as_int()?, vb.as_int()?);
                            match op {
                                Lt => sx < sy,
                                Gt => sx > sy,
                                Le => sx <= sy,
                                _ => sx >= sy,
                            }
                        }
                    }
                };
                Ok(Val::int(1, false, i128::from(r)).resize(w, false))
            }
            Shl | Shr => {
                let va = self.eval(a, w, s)?;
                let n = self.eval_self(b)?;
                let amount = n.as_int()?;
                if w > 128 {
                    return out("wide shift");
                }
                let x = va.as_u128();
                let r = if amount < 0 || amount >= i128::from(w) {
                    0
                } else if op == Shl {
                    x << amount
                } else {
                    x >> amount
                };
                Ok(Val::n(w, s, r))
            }
            _ => {
                let va = self.eval(a, w, s)?;
                let vb = self.eval(b, w, s)?;
                if w > 128 {
                    if matches!(op, And | Or | Xor) {
                        let bits = (0..w)
                            .map(|i| match op {
                                And => va.bit(i) & vb.bit(i),
                                Or => va.bit(i) | vb.bit(i),
                                _ => va.bit(i) ^ vb.bit(i),
                            })
                            .collect();
                        return Ok(Val::from_bits(w, s, bits));
                    }
                    return out("wide arithmetic");
                }
                let (x, y) = (va.as_u128(), vb.as_u128());
                let r = match op {
                    Add => x.wrapping_add(y),
                    Sub => x.wrapping_sub(y),
                    Mul => x.wrapping_mul(y),
                    And => x & y,
                    Or => x | y,
                    Xor => x ^ y,
                    Div | Mod => {
                        if y & mask(w) == 0 {
                            return out("division by zero");
                        }
                        if s {
                            let (sx, sy) = (va.as_int()?, vb.as_int()?);
                            (if op == Div {
                                sx.wrapping_div(sy)
                            } else {
                                sx.wrapping_rem(sy)
                            }) as u128
                        } else if op == Div {
                            x / y
                        } else {
                            x % y
                        }
                    }
                    _ => unreachable!(),
                };
                Ok(Val::n(w, s, r))
            }
        }
    }

    fn select_with(&mut self, base: &Expr, f: impl FnOnce(&Val) -> Res<Val>) -> Res<Val> {
        if let Expr::Ident(name) = base {
            let Some(v) = self.find(name) else {
                return out(format!("unresolved name `{name}`"));
            };
            return f(&v);
        }
        let v = self.eval_self(base)?;
        f(&v)
    }

    // ---- constant functions --------------------------------------------------------------

    pub fn call(&mut self, name: &Name, args: &[Expr]) -> Res<Val> {
        let Some(f) = self.scope.function(name) else {
            return out(format!("unknown function `{name}`"));
        };
        if f.args.len() != args.len() {
            return out(format!(
                "call of `{name}` with the wrong number of arguments"
            ));
        }
        let mut argv = Vec::with_capacity(args.len());
        for (e, (_, ty)) in args.iter().zip(&f.args) {
            let (aw, asg, arange) = self.decl_type(ty, false)?;
            let (sw, ss) = self.self_type(e)?;
            let v = self.eval(e, sw.max(aw), ss)?.resize(aw, ss);
            let mut v = v;
            v.s = asg;
            v.st = false;
            v.range = arange;
            argv.push(v);
        }
        let key = (name.clone(), argv);
        if let Some(v) = self.scope.memo_get(&key) {
            return Ok(v);
        }
        let result = self.run_function(&f, &key.1)?;
        self.scope.memo_put(key, result.clone());
        Ok(result)
    }

    fn run_function(&mut self, f: &FnDef, argv: &[Val]) -> Res<Val> {
        // A function sees the module scope, not the caller's locals: evaluate in a fresh frame.
        let saved_steps = self.steps;
        let mut frame: HashMap<Name, Val> = HashMap::new();
        self.locals.push(HashMap::new());
        let (rw, rs, rrange) = self.decl_type(&f.ret, true)?;
        let mut vars: HashMap<Name, Val> = HashMap::new();
        for ((n, ty), v) in f.args.iter().zip(argv) {
            let _ = ty;
            vars.insert(n.clone(), v.clone());
        }
        for (n, ty) in &f.locals {
            let (w, s, range) = self.decl_type(ty, false)?;
            let mut v = Val::int(w, s, 0);
            v.range = range;
            vars.insert(n.clone(), v);
        }
        let mut ret_var = Val::int(rw, rs, 0);
        ret_var.range = rrange;
        vars.insert(f.name.clone(), ret_var);
        std::mem::swap(self.locals.last_mut().unwrap(), &mut vars);
        frame.clear();
        let r = self.exec(&f.body);
        let vars = self.locals.pop().unwrap_or_default();
        self.steps = self.steps.max(saved_steps);
        r?;
        match vars.get(&f.name) {
            Some(v) => {
                let mut v = v.clone();
                v.s = rs;
                v.range = rrange;
                Ok(v)
            }
            None => out("function result missing"),
        }
    }

    fn tick(&mut self) -> Res<()> {
        self.steps += 1;
        if self.steps > STEP_BUDGET {
            return out("constant function step budget exceeded");
        }
        Ok(())
    }

    fn exec(&mut self, s: &Stmt) -> Res<()> {
        self.tick()?;
        match s {
            Stmt::Empty => Ok(()),
            Stmt::Block(v) => {
                for x in v {
                    self.exec(x)?;
                }
                Ok(())
            }
            Stmt::Assign(lv, rhs) => self.assign(lv, rhs),
            Stmt::If(c, a, b) => {
                if self.eval_self(c)?.is_true() {
                    self.exec(a)
                } else if let Some(b) = b {
                    self.exec(b)
                } else {
                    Ok(())
                }
            }
            Stmt::For(init, cond, step, body) => {
                self.exec(init)?;
                while self.eval_self(cond)?.is_true() {
                    self.tick()?;
                    self.exec(body)?;
                    self.exec(step)?;
                }
                Ok(())
            }
            Stmt::While(cond, body) => {
                while self.eval_self(cond)?.is_true() {
                    self.tick()?;
                    self.exec(body)?;
                }
                Ok(())
            }
        }
    }

    fn assign_value(&mut self, rhs: &Expr, target_w: u32) -> Res<Val> {
        let (sw, ss) = self.self_type(rhs)?;
        let w = sw.max(target_w);
        let v = self.eval(rhs, w, ss)?;
        Ok(v.resize(target_w, ss))
    }

    fn assign(&mut self, lv: &LValue, rhs: &Expr) -> Res<()> {
        let Some(target) = self.local(&lv.name) else {
            return out(format!("assignment to non-local `{}`", lv.name));
        };
        let (tw, ts, tr) = (target.w, target.s, target.range);
        match &lv.select {
            None => {
                let mut v = self.assign_value(rhs, tw)?;
                v.s = ts;
                v.st = false;
                v.range = tr;
                *self.locals.last_mut().unwrap().get_mut(&lv.name).unwrap() = v;
            }
            Some(sel) => {
                if tw == 0 {
                    return out("write out of range");
                }
                let range = tr.unwrap_or_else(|| BitRange::default_for(tw));
                let (lo, n) = match sel {
                    Select::Bit(i) => {
                        let idx = self.eval_self(i)?.as_i64()?;
                        let pos = range
                            .bit_pos(idx)
                            .ok_or_else(|| EvErr::Out("write out of range".into()))?;
                        (pos, 1)
                    }
                    Select::Part(a, b) => {
                        let (a, b) = (self.eval_self(a)?.as_i64()?, self.eval_self(b)?.as_i64()?);
                        range.part_span(a, b)?
                    }
                    Select::Plus(a, b) => {
                        let base = self.eval_self(a)?.as_i64()?;
                        let width = self.eval_self(b)?.as_i64()?;
                        range.plus_span(base, width)?
                    }
                };
                let v = self.assign_value(rhs, n)?;
                if lo < 0 || lo + i64::from(n) > i64::from(tw) {
                    return out("write out of range");
                }
                self.locals
                    .last_mut()
                    .unwrap()
                    .get_mut(&lv.name)
                    .unwrap()
                    .set_slice(lo, n, &v);
            }
        }
        Ok(())
    }
}

impl Val {
    pub fn as_u128(&self) -> u128 {
        match &self.b {
            Bits::N(v) => *v,
            Bits::W(b) => {
                b.iter()
                    .take(128)
                    .enumerate()
                    .fold(0u128, |a, (i, x)| if *x { a | (1u128 << i) } else { a })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_int_rejects_unsigned_2_pow_127_and_wide_values() {
        let mut big128 = Val::int(128, false, 0);
        big128.b = Bits::N(1u128 << 127);
        assert!(
            big128.as_int().is_err(),
            "unsigned +2^127 must not wrap to i128::MIN"
        );

        let mut bits129 = vec![false; 129];
        bits129[127] = true;
        let big129 = Val::from_bits(129, false, bits129);
        assert!(
            big129.as_int().is_err(),
            "129-bit unsigned +2^127 must not wrap to i128::MIN"
        );

        let mut max_i128 = Val::int(128, false, 0);
        max_i128.b = Bits::N(i128::MAX as u128);
        assert_eq!(max_i128.as_int().unwrap(), i128::MAX);

        let mut min_i128 = Val::int(128, true, 0);
        min_i128.b = Bits::N(1u128 << 127);
        assert_eq!(min_i128.as_int().unwrap(), i128::MIN);
    }

    struct EmptyScope;
    impl ScopeMut for EmptyScope {
        fn lookup(&self, _: &str) -> Option<Val> {
            None
        }
        fn lookup_ref(&self, _: &str) -> Option<&Val> {
            None
        }
        fn function(&self, _: &str) -> Option<std::sync::Arc<FnDef>> {
            None
        }
        fn memo_get(&self, _: &(Name, Vec<Val>)) -> Option<Val> {
            None
        }
        fn memo_put(&mut self, _: (Name, Vec<Val>), _: Val) {}
        fn lookup_module(&self, _: &str) -> Option<Val> {
            None
        }
    }

    #[test]
    fn concat_width_overflow_is_rejected() {
        let mut scope = EmptyScope;
        let mut ev = Evaluator::new(&mut scope);
        let wide = Expr::Num(Lit {
            width: Some(u32::MAX),
            signed: false,
            bits: vec![false],
        });
        let one = Expr::Num(Lit {
            width: Some(1),
            signed: false,
            bits: vec![true],
        });
        assert!(ev.self_type(&Expr::Concat(vec![wide, one])).is_err());
    }
}
