//! The pattern automaton of whole-design queries (RT-ARCH-1009).
//!
//! `-glob` and `-regexp` selectors of the flat evaluator are `lsearch -glob` and `lsearch -regexp`
//! over the whole rendered path. The term track cannot list the paths, so a selector becomes an
//! automaton that is stepped over the rendered prefix of a chain of cells: the state of a block-tree
//! node is `(term, state)`. This module is that automaton: a Thompson NFA over bytes with a lazily
//! built DFA, for the regular subset of the Tcl ARE and for globs. A construct outside the subset
//! (back-reference, lookaround, `\m \M \y \Y \A \Z`, embedded options) is an error that names it.
use anyhow::{bail, ensure, Result};
use std::collections::HashMap;

/// A set of bytes.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Set([bool; 256]);

impl Set {
    fn empty() -> Self {
        Set([false; 256])
    }
    fn any() -> Self {
        Set([true; 256])
    }
    fn one(b: u8) -> Self {
        let mut s = Self::empty();
        s.0[b as usize] = true;
        s
    }
    fn range(a: u8, b: u8) -> Self {
        let mut s = Self::empty();
        for c in a..=b {
            s.0[c as usize] = true;
        }
        s
    }
    fn union(&mut self, other: &Set) {
        for i in 0..256 {
            self.0[i] |= other.0[i];
        }
    }
    fn negate(&mut self) {
        for i in 0..256 {
            self.0[i] = !self.0[i];
        }
    }
}

fn class_set(name: &str) -> Result<Set> {
    let mut s = Set::empty();
    match name {
        "alpha" => {
            s.union(&Set::range(b'a', b'z'));
            s.union(&Set::range(b'A', b'Z'));
        }
        "digit" => s.union(&Set::range(b'0', b'9')),
        "alnum" => {
            s.union(&class_set("alpha")?);
            s.union(&class_set("digit")?);
        }
        "upper" => s.union(&Set::range(b'A', b'Z')),
        "lower" => s.union(&Set::range(b'a', b'z')),
        "space" => {
            for c in [b' ', b'\t', b'\n', b'\r', 0x0b, 0x0c] {
                s.0[c as usize] = true;
            }
        }
        "punct" => {
            for c in 33u8..127 {
                if !c.is_ascii_alphanumeric() {
                    s.0[c as usize] = true;
                }
            }
        }
        "xdigit" => {
            s.union(&Set::range(b'0', b'9'));
            s.union(&Set::range(b'a', b'f'));
            s.union(&Set::range(b'A', b'F'));
        }
        _ => bail!("the character class [:{name}:] is not supported in a pattern"),
    }
    Ok(s)
}

#[derive(Clone, Debug)]
enum Ast {
    Empty,
    Bytes(Set),
    Cat(Vec<Ast>),
    Alt(Vec<Ast>),
    Repeat(Box<Ast>, u32, Option<u32>),
    Bol,
    Eol,
    /// `^` and `$` of a newline-sensitive pattern: also at a newline.
    BolNl,
    EolNl,
    /// `\m` (b'm'), `\M`, `\y`, `\Y`.
    Word(u8),
    /// A lookahead: positive or negative.
    Look(bool, Box<Ast>),
}

/// The options of an ARE: the leading `(?bceimnpqstwx)` flags and the `***:` and `***=` directors.
#[derive(Clone, Copy, Debug, Default)]
struct Opts {
    icase: bool,
    expanded: bool,
    bre: bool,
    /// `.` and a negated bracket do not match a newline.
    dot_excludes_nl: bool,
    /// `^` and `$` also match at a newline.
    anchors_at_nl: bool,
}

enum Esc {
    Byte(u8),
    Set(Set),
    /// A character of two to four UTF-8 bytes.
    Seq(Vec<u8>),
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
    o: Opts,
}

fn fold(mut set: Set, icase: bool) -> Set {
    if icase {
        for c in b'a'..=b'z' {
            let u = c.to_ascii_uppercase();
            if set.0[c as usize] || set.0[u as usize] {
                set.0[c as usize] = true;
                set.0[u as usize] = true;
            }
        }
    }
    set
}

/// A character class over characters: its ASCII members, and when `negated` every non-ASCII
/// character (as its UTF-8 byte sequences) too.
fn char_class(ascii: Set, negated: bool) -> Ast {
    let mut a = ascii;
    for i in 128..256 {
        a.0[i] = false;
    }
    if !negated {
        return Ast::Bytes(a);
    }
    let cont = || Ast::Bytes(Set::range(0x80, 0xbf));
    Ast::Alt(vec![
        Ast::Bytes(a),
        Ast::Cat(vec![Ast::Bytes(Set::range(0xc0, 0xdf)), cont()]),
        Ast::Cat(vec![Ast::Bytes(Set::range(0xe0, 0xef)), cont(), cont()]),
        Ast::Cat(vec![
            Ast::Bytes(Set::range(0xf0, 0xf7)),
            cont(),
            cont(),
            cont(),
        ]),
    ])
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.at).copied()
    }
    fn skip_expanded(&mut self) {
        if !self.o.expanded {
            return;
        }
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() {
                self.at += 1;
            } else if c == b'#' {
                while self.peek().is_some_and(|c| c != b'\n') {
                    self.at += 1;
                }
            } else {
                break;
            }
        }
    }
    fn lit(&self, b: u8) -> Ast {
        Ast::Bytes(fold(Set::one(b), self.o.icase))
    }
    fn seq(&self, bytes: &[u8]) -> Ast {
        Ast::Cat(bytes.iter().map(|b| self.lit(*b)).collect())
    }
    fn alt(&mut self, in_group: bool) -> Result<Ast> {
        let mut branches = vec![self.cat(in_group)?];
        loop {
            self.skip_expanded();
            if !self.o.bre && self.peek() == Some(b'|') {
                self.at += 1;
                branches.push(self.cat(in_group)?);
            } else if self.o.bre
                && self.peek() == Some(b'\\')
                && self.s.get(self.at + 1) == Some(&b'|')
            {
                self.at += 2;
                branches.push(self.cat(in_group)?);
            } else {
                break;
            }
        }
        Ok(if branches.len() == 1 {
            branches.pop().unwrap()
        } else {
            Ast::Alt(branches)
        })
    }
    fn at_close(&self) -> bool {
        if self.o.bre {
            self.peek() == Some(b'\\') && self.s.get(self.at + 1) == Some(&b')')
        } else {
            self.peek() == Some(b')')
        }
    }
    fn cat(&mut self, in_group: bool) -> Result<Ast> {
        let mut items = Vec::new();
        loop {
            self.skip_expanded();
            let Some(c) = self.peek() else { break };
            if c == b'|' && !self.o.bre {
                break;
            }
            if self.o.bre && c == b'\\' && self.s.get(self.at + 1) == Some(&b'|') {
                break;
            }
            if self.at_close() {
                break;
            }
            let first = items.is_empty();
            let atom = self.atom(first, in_group)?;
            items.push(self.quantified(atom)?);
        }
        Ok(match items.len() {
            0 => Ast::Empty,
            1 => items.pop().unwrap(),
            _ => Ast::Cat(items),
        })
    }
    fn number(&mut self) -> Option<u32> {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        std::str::from_utf8(&self.s[start..self.at])
            .ok()
            .and_then(|t| t.parse().ok())
    }
    fn quantified(&mut self, mut atom: Ast) -> Result<Ast> {
        if matches!(atom, Ast::Look(..) | Ast::Word(_)) {
            return Ok(atom);
        }
        loop {
            self.skip_expanded();
            let (min, max) = match self.peek() {
                Some(b'*') => {
                    self.at += 1;
                    (0, None)
                }
                Some(b'+') if !self.o.bre => {
                    self.at += 1;
                    (1, None)
                }
                Some(b'?') if !self.o.bre => {
                    self.at += 1;
                    (0, Some(1))
                }
                Some(b'{') if !self.o.bre => {
                    let save = self.at;
                    self.at += 1;
                    match self.bound()? {
                        Some(b) => b,
                        None => {
                            self.at = save;
                            return Ok(atom);
                        }
                    }
                }
                Some(b'\\') if self.o.bre && self.s.get(self.at + 1) == Some(&b'{') => {
                    self.at += 2;
                    self.bound()?
                        .ok_or_else(|| anyhow::anyhow!("invalid repetition bound"))?
                }
                _ => return Ok(atom),
            };
            // A lazy marker selects the same set of strings.
            if !self.o.bre && self.peek() == Some(b'?') {
                self.at += 1;
            }
            atom = Ast::Repeat(Box::new(atom), min, max);
        }
    }
    /// After `{` (or `\{`): `m`, `m,` or `m,n` and the closing brace.
    fn bound(&mut self) -> Result<Option<(u32, Option<u32>)>> {
        let Some(min) = self.number() else {
            return Ok(None);
        };
        let max = if self.peek() == Some(b',') {
            self.at += 1;
            if matches!(self.peek(), Some(b'}') | Some(b'\\')) {
                None
            } else {
                Some(
                    self.number()
                        .ok_or_else(|| anyhow::anyhow!("invalid repetition bound"))?,
                )
            }
        } else {
            Some(min)
        };
        if self.o.bre {
            ensure!(
                self.peek() == Some(b'\\') && self.s.get(self.at + 1) == Some(&b'}'),
                "unterminated repetition bound"
            );
            self.at += 2;
        } else {
            ensure!(self.peek() == Some(b'}'), "unterminated repetition bound");
            self.at += 1;
        }
        ensure!(
            max.is_none_or(|m| m >= min) && min <= 255,
            "invalid repetition bound"
        );
        Ok(Some((min, max)))
    }
    fn hex(&mut self, max: usize) -> Result<u32> {
        let start = self.at;
        while self.at - start < max && self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
            self.at += 1;
        }
        ensure!(self.at > start, "an escape needs hexadecimal digits");
        Ok(u32::from_str_radix(
            std::str::from_utf8(&self.s[start..self.at])?,
            16,
        )?)
    }
    fn codepoint(&self, v: u32) -> Result<Esc> {
        let ch = char::from_u32(v).ok_or_else(|| anyhow::anyhow!("an invalid character value"))?;
        let mut buf = [0u8; 4];
        let enc = ch.encode_utf8(&mut buf).as_bytes().to_vec();
        Ok(if enc.len() == 1 {
            Esc::Byte(enc[0])
        } else {
            Esc::Seq(enc)
        })
    }
    fn escape(&mut self) -> Result<Esc> {
        let Some(c) = self.peek() else {
            bail!("a pattern ends in a backslash");
        };
        self.at += 1;
        let digit = || Set::range(b'0', b'9');
        let word = || {
            let mut s = Set::range(b'a', b'z');
            s.union(&Set::range(b'A', b'Z'));
            s.union(&digit());
            s.union(&Set::one(b'_'));
            s
        };
        let space = || class_set("space").unwrap();
        let neg = |mut s: Set| {
            s.negate();
            for i in 128..256 {
                s.0[i] = false;
            }
            s
        };
        let one = Esc::Byte;
        Ok(match c {
            b'd' => Esc::Set(digit()),
            b'D' => Esc::Set(neg(digit())),
            b'w' => Esc::Set(word()),
            b'W' => Esc::Set(neg(word())),
            b's' => Esc::Set(space()),
            b'S' => Esc::Set(neg(space())),
            b'n' => one(b'\n'),
            b't' => one(b'\t'),
            b'r' => one(b'\r'),
            b'a' => one(7),
            b'b' => one(8),
            b'e' => one(0x1b),
            b'f' => one(0x0c),
            b'v' => one(0x0b),
            b'B' => one(b'\\'),
            b'0' => {
                let mut v = 0u32;
                let mut n = 0;
                while n < 2 && self.peek().is_some_and(|c| (b'0'..=b'7').contains(&c)) {
                    v = v * 8 + u32::from(self.peek().unwrap() - b'0');
                    self.at += 1;
                    n += 1;
                }
                self.codepoint(v)?
            }
            b'x' => {
                let v = self.hex(usize::MAX)?;
                self.codepoint(v)?
            }
            b'u' => {
                let v = self.hex(4)?;
                self.codepoint(v)?
            }
            b'U' => {
                let v = self.hex(8)?;
                self.codepoint(v)?
            }
            b'c' => {
                let Some(x) = self.peek() else {
                    bail!("\\c needs a character");
                };
                self.at += 1;
                self.codepoint(u32::from(x & 0x1f))?
            }
            b'1'..=b'9' => bail!(
                "a back-reference \\{} is not supported yet in a pattern",
                c as char
            ),
            c if c.is_ascii_alphabetic() => bail!(
                "the escape \\{} is not a character, class or assertion",
                c as char
            ),
            c => one(c),
        })
    }
    fn range_follows(&self) -> bool {
        self.peek() == Some(b'-') && self.s.get(self.at + 1).is_some_and(|n| *n != b']')
    }
    fn bracket(&mut self) -> Result<Ast> {
        let mut set = Set::empty();
        let negate = self.peek() == Some(b'^');
        if negate {
            self.at += 1;
        }
        let mut first = true;
        loop {
            let Some(c) = self.peek() else {
                bail!("a bracket expression is not closed");
            };
            if c == b']' && !first {
                self.at += 1;
                break;
            }
            first = false;
            if c == b'[' && self.s.get(self.at + 1) == Some(&b':') {
                let rest = &self.s[self.at + 2..];
                if let Some(end) = rest.windows(2).position(|w| w == b":]") {
                    let name = std::str::from_utf8(&rest[..end])?.to_string();
                    set.union(&class_set(&name)?);
                    self.at += 2 + end + 2;
                    ensure!(!self.range_follows(), "invalid range start");
                    continue;
                }
            }
            if c == b'[' && matches!(self.s.get(self.at + 1), Some(b'.') | Some(b'=')) {
                bail!("collating elements and equivalence classes are not supported in a pattern");
            }
            ensure!(
                c < 0x80,
                "a non-ASCII member of a bracket expression is not supported"
            );
            self.at += 1;
            let low = if c == b'\\' && !self.o.bre {
                match self.escape()? {
                    Esc::Byte(byte) => byte,
                    Esc::Set(class) => {
                        ensure!(!self.range_follows(), "invalid range start");
                        set.union(&class);
                        continue;
                    }
                    Esc::Seq(_) => {
                        bail!("a non-ASCII escape inside a bracket expression is not supported")
                    }
                }
            } else {
                c
            };
            if self.range_follows() {
                self.at += 1;
                let mut high = self.peek().unwrap();
                self.at += 1;
                if high == b'\\' && !self.o.bre {
                    let Esc::Byte(byte) = self.escape()? else {
                        bail!("invalid range end");
                    };
                    high = byte;
                }
                ensure!(
                    low <= high,
                    "a range in a bracket expression runs backwards"
                );
                set.union(&Set::range(low, high));
            } else {
                set.0[low as usize] = true;
            }
        }
        let mut set = fold(set, self.o.icase);
        if negate {
            set.negate();
            if self.o.dot_excludes_nl {
                set.0[b'\n' as usize] = false;
            }
        }
        Ok(char_class(set, negate))
    }
    fn any_char(&self) -> Ast {
        let mut s = Set::any();
        if self.o.dot_excludes_nl {
            s.0[b'\n' as usize] = false;
        }
        char_class(s, true)
    }
    fn atom(&mut self, first: bool, in_group: bool) -> Result<Ast> {
        let c = self.peek().unwrap();
        self.at += 1;
        let bol = || {
            if self.o.anchors_at_nl {
                Ast::BolNl
            } else {
                Ast::Bol
            }
        };
        let eol = || {
            if self.o.anchors_at_nl {
                Ast::EolNl
            } else {
                Ast::Eol
            }
        };
        if self.o.bre {
            // A basic RE: groups and bounds are escaped, `+ ? | ( ) { }` are literal, `*` first is
            // literal, `^` is an anchor only first and `$` only last.
            return Ok(match c {
                b'\\' => {
                    let Some(n) = self.peek() else {
                        bail!("a pattern ends in a backslash");
                    };
                    if n == b'(' {
                        self.at += 1;
                        let inner = self.alt(true)?;
                        ensure!(self.at_close(), "a group is not closed");
                        self.at += 2;
                        inner
                    } else if matches!(n, b'm' | b'M' | b'y' | b'Y') {
                        self.at += 1;
                        Ast::Word(n)
                    } else if matches!(n, b'A' | b'Z') {
                        self.at += 1;
                        if n == b'A' {
                            Ast::Bol
                        } else {
                            Ast::Eol
                        }
                    } else {
                        match self.escape()? {
                            Esc::Byte(byte) => self.literal(byte),
                            Esc::Set(s) => Ast::Bytes(s),
                            Esc::Seq(b) => self.seq(&b),
                        }
                    }
                }
                b'.' => self.any_char(),
                b'[' => self.bracket()?,
                b'^' if first => bol(),
                b'$' if self.peek().is_none() || self.at_close() => eol(),
                b'*' if first => self.lit(b'*'),
                c => self.literal(c),
            });
        }
        Ok(match c {
            b'(' => {
                if self.peek() == Some(b'?') {
                    match self.s.get(self.at + 1) {
                        Some(b':') => self.at += 2,
                        Some(&k @ (b'=' | b'!')) => {
                            self.at += 2;
                            let inner = self.alt(true)?;
                            ensure!(self.peek() == Some(b')'), "a group is not closed");
                            self.at += 1;
                            return Ok(Ast::Look(k == b'=', Box::new(inner)));
                        }
                        _ => bail!("a (? construct other than (?: (?= (?! is not supported in a pattern (embedded options only lead the pattern; lookbehind is an error in Tcl too)"),
                    }
                }
                let inner = self.alt(true)?;
                ensure!(self.peek() == Some(b')'), "a group is not closed");
                self.at += 1;
                inner
            }
            b'.' => self.any_char(),
            b'[' => self.bracket()?,
            b'^' => bol(),
            b'$' => eol(),
            b'\\' => match self.peek() {
                Some(k @ (b'm' | b'M' | b'y' | b'Y')) => {
                    self.at += 1;
                    Ast::Word(k)
                }
                Some(b'A') => {
                    self.at += 1;
                    Ast::Bol
                }
                Some(b'Z') => {
                    self.at += 1;
                    Ast::Eol
                }
                _ => match self.escape()? {
                    Esc::Byte(byte) => self.literal(byte),
                    Esc::Set(s) => Ast::Bytes(s),
                    Esc::Seq(b) => self.seq(&b),
                },
            },
            b'*' | b'+' | b'?' => bail!("a quantifier follows nothing"),
            c => self.literal(c),
        })
        .map(|a| {
            let _ = in_group;
            a
        })
    }
    /// A literal character whose first byte `c` was just read.
    fn literal(&mut self, c: u8) -> Ast {
        if c < 0x80 {
            return self.lit(c);
        }
        let extra = match c {
            0xc0..=0xdf => 1,
            0xe0..=0xef => 2,
            _ => 3,
        };
        let mut bytes = vec![c];
        for _ in 0..extra {
            if let Some(b) = self.peek() {
                bytes.push(b);
                self.at += 1;
            }
        }
        Ast::Cat(bytes.iter().map(|b| Ast::Bytes(Set::one(*b))).collect())
    }
}

/// A compiled `-glob` or `-regexp` selector.
#[derive(Clone, Debug)]
enum Node {
    Bytes(Set, usize),
    Split(usize, usize),
    Eps(usize),
    Bol(usize),
    Eol(usize),
    BolNl(usize),
    EolNl(usize),
    Word(u8, usize),
    Look {
        positive: bool,
        entry: usize,
        next: usize,
    },
    LookEnd,
    Match,
}

struct Builder {
    nodes: Vec<Node>,
}

impl Builder {
    fn push(&mut self, n: Node) -> usize {
        self.nodes.push(n);
        self.nodes.len() - 1
    }
    /// Compile `ast` so that it continues to `next`; return its entry.
    fn build(&mut self, ast: &Ast, next: usize) -> usize {
        match ast {
            Ast::Empty => next,
            Ast::Bytes(s) => self.push(Node::Bytes(s.clone(), next)),
            Ast::Bol => self.push(Node::Bol(next)),
            Ast::Eol => self.push(Node::Eol(next)),
            Ast::BolNl => self.push(Node::BolNl(next)),
            Ast::EolNl => self.push(Node::EolNl(next)),
            Ast::Word(k) => self.push(Node::Word(*k, next)),
            Ast::Look(positive, inner) => {
                let end = self.push(Node::LookEnd);
                let entry = self.build(inner, end);
                self.push(Node::Look {
                    positive: *positive,
                    entry,
                    next,
                })
            }
            Ast::Cat(items) => {
                let mut next = next;
                for item in items.iter().rev() {
                    next = self.build(item, next);
                }
                next
            }
            Ast::Alt(items) => {
                let mut entry = self.build(&items[items.len() - 1], next);
                for item in items[..items.len() - 1].iter().rev() {
                    let e = self.build(item, next);
                    entry = self.push(Node::Split(e, entry));
                }
                entry
            }
            Ast::Repeat(inner, min, max) => {
                let mut next = next;
                match max {
                    None => {
                        let loop_node = self.push(Node::Eps(0));
                        let body = self.build(inner, loop_node);
                        let split = self.push(Node::Split(body, next));
                        self.nodes[loop_node] = Node::Eps(split);
                        next = split;
                    }
                    Some(max) => {
                        for _ in *min..*max {
                            let body = self.build(inner, next);
                            next = self.push(Node::Split(body, next));
                        }
                    }
                }
                for _ in 0..*min {
                    next = self.build(inner, next);
                }
                next
            }
        }
    }
}

/// The class of the character before or after a position, for `\m \M \y \Y`, `^` and `$`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    /// Before the first character (for `prev`) or after the last (for `next`).
    Edge,
    Word,
    Other,
    Newline,
}

fn side_of(byte: u8) -> Side {
    if byte == b'\n' {
        Side::Newline
    } else if byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80 {
        Side::Word
    } else {
        Side::Other
    }
}

fn prev_code(side: Side) -> u8 {
    match side {
        Side::Edge => 0,
        Side::Other => 1,
        Side::Word => 2,
        Side::Newline => 3,
    }
}

fn prev_side(code: u8) -> Side {
    match code {
        0 => Side::Edge,
        1 => Side::Other,
        2 => Side::Word,
        _ => Side::Newline,
    }
}

/// A lookahead being tried from some position: its live threads. A lookahead may hold lookaheads.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
struct Guard {
    positive: bool,
    threads: Vec<Thread>,
}

/// A thread of the automaton: a node and the lookaheads it still depends on.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
struct Thread {
    node: usize,
    guards: Vec<Guard>,
}

impl Thread {
    fn new(node: usize) -> Self {
        Thread {
            node,
            guards: Vec::new(),
        }
    }
}

/// A DFA state of a [`Pattern`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct State(u32);

#[derive(Clone, PartialEq, Eq, Hash)]
struct StateKey {
    threads: Vec<Thread>,
    prev: u8,
}

pub struct Pattern {
    nodes: Vec<Node>,
    entry: usize,
    unanchored: bool,
    ids: HashMap<StateKey, u32>,
    states: Vec<StateKey>,
    sticky: Option<u32>,
    steps: HashMap<(u32, u8), u32>,
}
impl Pattern {
    /// A Tcl `-regexp` selector (an ARE): the leading `(?bceimnpqstwx)` flags and the `***:` and
    /// `***=` directors, `\m \M \y \Y \A \Z`, lookahead (nested too), and every escape of the ARE
    /// except the back-reference.
    pub fn regexp(text: &str) -> Result<Self> {
        let mut rest = text;
        let mut o = Opts::default();
        let mut literal = false;
        if let Some(r) = rest.strip_prefix("***:") {
            rest = r;
        } else if let Some(r) = rest.strip_prefix("***=") {
            rest = r;
            literal = true;
        }
        if !literal {
            if let Some(r) = rest.strip_prefix("(?") {
                if let Some(end) = r.find(')') {
                    let flags = &r[..end];
                    if !flags.is_empty() && flags.bytes().all(|c| b"bceimnpqstwx".contains(&c)) {
                        for f in flags.bytes() {
                            match f {
                                b'b' => o.bre = true,
                                b'e' => o.bre = false,
                                b'c' => o.icase = false,
                                b'i' => o.icase = true,
                                b'm' | b'n' => {
                                    o.dot_excludes_nl = true;
                                    o.anchors_at_nl = true;
                                }
                                b'p' => {
                                    o.dot_excludes_nl = true;
                                    o.anchors_at_nl = false;
                                }
                                b'w' => {
                                    o.dot_excludes_nl = false;
                                    o.anchors_at_nl = true;
                                }
                                b's' => {
                                    o.dot_excludes_nl = false;
                                    o.anchors_at_nl = false;
                                }
                                b'q' => literal = true,
                                b'x' => o.expanded = true,
                                _ => {}
                            }
                        }
                        rest = &r[end + 1..];
                    }
                }
            }
        }
        let mut parser = Parser {
            s: rest.as_bytes(),
            at: 0,
            o,
        };
        let ast = if literal {
            let bytes = rest.as_bytes();
            Ast::Cat(bytes.iter().map(|b| parser.lit(*b)).collect())
        } else {
            let ast = parser.alt(false)?;
            ensure!(parser.at == rest.len(), "an unmatched ) in the pattern");
            ast
        };
        Ok(Self::compile(&ast, true))
    }

    /// A Tcl `-glob` selector: anchored, `*`, `?`, `[...]` and `\`.
    pub fn glob(text: &str) -> Result<Self> {
        let s = text.as_bytes();
        let mut items = Vec::new();
        let mut at = 0;
        while at < s.len() {
            let c = s[at];
            at += 1;
            items.push(match c {
                b'*' => Ast::Repeat(Box::new(Ast::Bytes(Set::any())), 0, None),
                b'?' => Ast::Bytes(Set::any()),
                b'\\' if at < s.len() => {
                    at += 1;
                    Ast::Bytes(Set::one(s[at - 1]))
                }
                b'[' => {
                    let mut set = Set::empty();
                    loop {
                        ensure!(at < s.len(), "a glob bracket is not closed");
                        let mut low = s[at];
                        at += 1;
                        if low == b']' {
                            break;
                        }
                        if low == b'\\' && at < s.len() {
                            low = s[at];
                            at += 1;
                        }
                        if at + 1 < s.len() && s[at] == b'-' && s[at + 1] != b']' {
                            let mut high = s[at + 1];
                            at += 2;
                            if high == b'\\' && at < s.len() {
                                high = s[at];
                                at += 1;
                            }
                            let (a, b) = if low <= high {
                                (low, high)
                            } else {
                                (high, low)
                            };
                            set.union(&Set::range(a, b));
                        } else {
                            set.0[low as usize] = true;
                        }
                    }
                    Ast::Bytes(set)
                }
                c => Ast::Bytes(Set::one(c)),
            });
        }
        let ast = Ast::Cat(vec![Ast::Bol, Ast::Cat(items), Ast::Eol]);
        Ok(Self::compile(&ast, false))
    }

    fn compile(ast: &Ast, unanchored: bool) -> Self {
        let mut b = Builder { nodes: Vec::new() };
        let m = b.push(Node::Match);
        let entry = b.build(ast, m);
        let mut p = Pattern {
            nodes: b.nodes,
            entry,
            unanchored,
            ids: HashMap::new(),
            states: Vec::new(),
            sticky: None,
            steps: HashMap::new(),
        };
        p.intern(vec![Thread::new(entry)], Side::Edge);
        p
    }

    fn intern(&mut self, mut threads: Vec<Thread>, prev: Side) -> u32 {
        threads.sort();
        threads.dedup();
        let key = StateKey {
            threads,
            prev: prev_code(prev),
        };
        if let Some(id) = self.ids.get(&key) {
            return *id;
        }
        let id = self.states.len() as u32;
        self.ids.insert(key.clone(), id);
        self.states.push(key);
        id
    }

    fn word_holds(kind: u8, prev: Side, next: Side) -> bool {
        let before = prev == Side::Word;
        let after = next == Side::Word;
        match kind {
            b'm' => !before && after,
            b'M' => before && !after,
            b'y' => before != after,
            _ => before == after,
        }
    }

    /// Follow the nodes that read no byte at a position whose previous character class is `prev`
    /// and whose next is `next`; return the threads that wait for a byte (or have matched or
    /// ended a lookahead), with the lookaheads they depend on resolved as far as this position
    /// decides them.
    fn settle(&self, threads: &[Thread], prev: Side, next: Side) -> Vec<Thread> {
        let mut out: Vec<Thread> = Vec::new();
        let mut seen: Vec<Thread> = Vec::new();
        let mut stack: Vec<Thread> = threads.to_vec();
        while let Some(t) = stack.pop() {
            if seen.contains(&t) {
                continue;
            }
            seen.push(t.clone());
            let go = |stack: &mut Vec<Thread>, to: usize, guards: Vec<Guard>| {
                stack.push(Thread { node: to, guards })
            };
            match &self.nodes[t.node] {
                Node::Split(a, b) => {
                    go(&mut stack, *a, t.guards.clone());
                    go(&mut stack, *b, t.guards);
                }
                Node::Eps(a) => go(&mut stack, *a, t.guards),
                Node::Bol(a) => {
                    if prev == Side::Edge {
                        go(&mut stack, *a, t.guards)
                    }
                }
                Node::BolNl(a) => {
                    if matches!(prev, Side::Edge | Side::Newline) {
                        go(&mut stack, *a, t.guards)
                    }
                }
                Node::Eol(a) => {
                    if next == Side::Edge {
                        go(&mut stack, *a, t.guards)
                    }
                }
                Node::EolNl(a) => {
                    if matches!(next, Side::Edge | Side::Newline) {
                        go(&mut stack, *a, t.guards)
                    }
                }
                Node::Word(k, a) => {
                    if Self::word_holds(*k, prev, next) {
                        go(&mut stack, *a, t.guards)
                    }
                }
                Node::Look {
                    positive,
                    entry,
                    next: after,
                } => {
                    let mut g = t.guards;
                    g.push(Guard {
                        positive: *positive,
                        threads: vec![Thread::new(*entry)],
                    });
                    g.sort();
                    go(&mut stack, *after, g);
                }
                Node::Bytes(..) | Node::Match | Node::LookEnd => {
                    if let Some(g) = self.settle_guards(t.guards, prev, next) {
                        out.push(Thread {
                            node: t.node,
                            guards: g,
                        });
                    }
                }
            }
        }
        out
    }

    /// Resolve the lookaheads of a thread at this position: one that has reached its end is
    /// satisfied (positive, dropped) or violated (negative, the thread dies); at the end of the text
    /// a positive one still unsatisfied kills the thread and a negative one is dropped.
    fn settle_guards(&self, guards: Vec<Guard>, prev: Side, next: Side) -> Option<Vec<Guard>> {
        let mut kept = Vec::new();
        for g in guards {
            let live = self.settle(&g.threads, prev, next);
            let reached = live
                .iter()
                .any(|t| matches!(self.nodes[t.node], Node::LookEnd) && t.guards.is_empty());
            if reached {
                if g.positive {
                    continue;
                }
                return None;
            }
            if next == Side::Edge {
                if g.positive {
                    return None;
                }
                continue;
            }
            kept.push(Guard {
                positive: g.positive,
                threads: live,
            });
        }
        Some(kept)
    }

    /// The state before any byte.
    pub fn start(&self) -> State {
        State(0)
    }

    /// The threads that read `byte` from settled threads; a thread at `Match` or `LookEnd` stays
    /// while its lookaheads are open.
    fn advance(&self, threads: &[Thread], byte: u8) -> Vec<Thread> {
        let mut out = Vec::new();
        for t in threads {
            let Some(guards) = self.advance_guards(&t.guards, byte) else {
                continue;
            };
            match &self.nodes[t.node] {
                Node::Bytes(s, to) if s.0[byte as usize] => out.push(Thread { node: *to, guards }),
                Node::Match | Node::LookEnd if !t.guards.is_empty() => out.push(Thread {
                    node: t.node,
                    guards,
                }),
                _ => {}
            }
        }
        out
    }

    fn advance_guards(&self, guards: &[Guard], byte: u8) -> Option<Vec<Guard>> {
        let mut out = Vec::new();
        for g in guards {
            let threads = self.advance(&g.threads, byte);
            if threads.is_empty() {
                if g.positive {
                    return None;
                }
                continue;
            }
            out.push(Guard {
                positive: g.positive,
                threads,
            });
        }
        Some(out)
    }

    /// The state after `byte`.
    pub fn step(&mut self, state: State, byte: u8) -> State {
        if let Some(next) = self.steps.get(&(state.0, byte)) {
            return State(*next);
        }
        let key = self.states[state.0 as usize].clone();
        let next = if self.sticky == Some(state.0) {
            state.0
        } else {
            let settled = self.settle(&key.threads, prev_side(key.prev), side_of(byte));
            let matched = settled
                .iter()
                .any(|t| matches!(self.nodes[t.node], Node::Match) && t.guards.is_empty());
            if matched {
                self.sticky_state()
            } else {
                let mut targets = self.advance(&settled, byte);
                if self.unanchored {
                    targets.push(Thread::new(self.entry));
                }
                self.intern(targets, side_of(byte))
            }
        };
        self.steps.insert((state.0, byte), next);
        State(next)
    }

    fn sticky_state(&mut self) -> u32 {
        if let Some(s) = self.sticky {
            return s;
        }
        let id = self.states.len() as u32;
        self.states.push(StateKey {
            threads: Vec::new(),
            prev: 1,
        });
        self.sticky = Some(id);
        id
    }

    /// The state after every byte of `text` from `state`.
    pub fn feed(&mut self, mut state: State, text: &str) -> State {
        for b in text.bytes() {
            state = self.step(state, b);
        }
        state
    }

    /// Whether the text read so far is a match when it ends here.
    pub fn accepts(&self, state: State) -> bool {
        if self.sticky == Some(state.0) {
            return true;
        }
        let key = &self.states[state.0 as usize];
        self.settle(&key.threads, prev_side(key.prev), Side::Edge)
            .iter()
            .any(|t| matches!(self.nodes[t.node], Node::Match) && t.guards.is_empty())
    }

    /// Whether no continuation can ever match (a dead state), so a walk may stop.
    pub fn dead(&self, state: State) -> bool {
        if self.sticky == Some(state.0) {
            return false;
        }
        let key = &self.states[state.0 as usize];
        let prev = prev_side(key.prev);
        [Side::Word, Side::Other, Side::Newline, Side::Edge]
            .iter()
            .all(|next| self.settle(&key.threads, prev, *next).is_empty())
    }

    /// Whole-text match.
    pub fn is_match(&mut self, text: &str) -> bool {
        let start = self.start();
        let end = self.feed(start, text);
        self.accepts(end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regexp_basics() {
        let mut p = Pattern::regexp(r"^DC/HALL/rows\[[0-9]+\]/row$").unwrap();
        assert!(p.is_match("DC/HALL/rows[12]/row"));
        assert!(!p.is_match("DC/HALL/rows[]/row"));
        assert!(!p.is_match("xDC/HALL/rows[1]/row"));
        let mut u = Pattern::regexp("b+c").unwrap();
        assert!(u.is_match("abbcd") && !u.is_match("ac"));
        let mut e = Pattern::regexp("^(a|bc)*$").unwrap();
        assert!(e.is_match("") && e.is_match("abca") && !e.is_match("b"));
    }

    #[test]
    fn case_insensitive_ranges_use_literal_escape_endpoints() {
        for expr in [r"(?i)[a-\x7a]", r"(?i)[\x61-z]", r"(?i)[\u0061-\u007a]"] {
            let mut pattern = Pattern::regexp(expr).unwrap();
            for letter in ["a", "M", "z"] {
                assert!(pattern.is_match(letter), "{expr}: {letter}");
            }
            assert!(!pattern.is_match("-"), "{expr}");
        }
        for expr in [r"(?i)[a-\d]", r"(?i)[\w-z]"] {
            assert!(Pattern::regexp(expr).is_err(), "{expr}");
        }
    }

    #[test]
    fn glob_basics() {
        let mut p = Pattern::glob("DC/rows[*]/p[0-9]").unwrap();
        assert!(!p.is_match("DC/rows[1]/p3"));
        let mut q = Pattern::glob(r"DC/rows\[*\]/p?").unwrap();
        assert!(q.is_match("DC/rows[1]/x/y]/p3"));
        assert!(!q.is_match("DC/rows[1]/p33"));
    }

    #[test]
    fn unsupported_constructs_are_named() {
        for bad in [r"(a)\1", "*a", r"(?<=a)b", r"(?<!a)b", r"a(?i)b"] {
            assert!(Pattern::regexp(bad).is_err(), "{bad}");
        }
    }
}
