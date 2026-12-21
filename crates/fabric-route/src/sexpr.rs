//! Minimal Specctra S-expression reader.
//!
//! Specctra quotes strings with the character declared by
//! `(string_quote <char>)`, and that declaration itself contains the bare
//! quote character, so the reader treats the token after `string_quote` as a
//! single raw character.

use crate::RouteError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sexp {
    Atom(String),
    List(Vec<Sexp>),
}

impl Sexp {
    pub fn atom(&self) -> Option<&str> {
        match self {
            Sexp::Atom(s) => Some(s),
            Sexp::List(_) => None,
        }
    }

    pub fn list(&self) -> Option<&[Sexp]> {
        match self {
            Sexp::List(items) => Some(items),
            Sexp::Atom(_) => None,
        }
    }

    /// The head keyword of a list, such as `wire` in `(wire ...)`.
    pub fn head(&self) -> Option<&str> {
        self.list()
            .and_then(|items| items.first())
            .and_then(Sexp::atom)
    }

    /// Items after the head keyword.
    pub fn args(&self) -> &[Sexp] {
        match self.list() {
            Some(items) if !items.is_empty() => &items[1..],
            _ => &[],
        }
    }

    /// Child lists whose head is `name`.
    pub fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Sexp> + 'a {
        self.args()
            .iter()
            .filter(move |item| item.head() == Some(name))
    }

    /// The first child list whose head is `name`.
    pub fn child(&self, name: &str) -> Option<&Sexp> {
        self.args().iter().find(|item| item.head() == Some(name))
    }

    /// Atom arguments, skipping nested lists.
    pub fn atoms(&self) -> impl Iterator<Item = &str> {
        self.args().iter().filter_map(Sexp::atom)
    }
}

pub fn parse(text: &str) -> Result<Sexp, RouteError> {
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    // Freerouting SES files quote with `"` without declaring it.
    let mut quote: Option<u8> = Some(b'"');
    let mut stack: Vec<Vec<Sexp>> = Vec::new();
    let mut root: Option<Sexp> = None;
    let mut raw_next = false;

    while pos < bytes.len() {
        let c = bytes[pos];
        if c.is_ascii_whitespace() {
            pos += 1;
            continue;
        }
        if raw_next {
            // The character declared by `(string_quote <char>)`.
            if c == b'(' || c == b')' || !c.is_ascii() || c.is_ascii_control() {
                return Err(RouteError::Parse(format!(
                    "missing quote character after string_quote at byte {pos}"
                )));
            }
            raw_next = false;
            quote = Some(c);
            push(&mut stack, &mut root, Sexp::Atom((c as char).to_string()))?;
            pos += 1;
            continue;
        }
        match c {
            b'(' => {
                stack.push(Vec::new());
                pos += 1;
            }
            b')' => {
                let items = stack
                    .pop()
                    .ok_or_else(|| RouteError::Parse(format!("unbalanced ')' at byte {pos}")))?;
                push(&mut stack, &mut root, Sexp::List(items))?;
                pos += 1;
            }
            _ if Some(c) == quote => {
                let start = pos + 1;
                let end = bytes[start..]
                    .iter()
                    .position(|b| *b == c)
                    .map(|offset| start + offset)
                    .ok_or_else(|| {
                        RouteError::Parse(format!("unterminated string at byte {pos}"))
                    })?;
                let value = std::str::from_utf8(&bytes[start..end])
                    .map_err(|_| RouteError::Parse("non-UTF-8 string".into()))?;
                push(&mut stack, &mut root, Sexp::Atom(value.to_string()))?;
                pos = end + 1;
            }
            _ => {
                let start = pos;
                while pos < bytes.len()
                    && !bytes[pos].is_ascii_whitespace()
                    && bytes[pos] != b'('
                    && bytes[pos] != b')'
                {
                    pos += 1;
                }
                let value = std::str::from_utf8(&bytes[start..pos])
                    .map_err(|_| RouteError::Parse("non-UTF-8 atom".into()))?;
                if value == "string_quote" {
                    raw_next = true;
                }
                push(&mut stack, &mut root, Sexp::Atom(value.to_string()))?;
            }
        }
    }
    if raw_next {
        return Err(RouteError::Parse(
            "missing quote character after string_quote at end of input".into(),
        ));
    }
    if !stack.is_empty() {
        return Err(RouteError::Parse("unbalanced '(' at end of input".into()));
    }
    root.ok_or_else(|| RouteError::Parse("empty input".into()))
}

fn push(stack: &mut [Vec<Sexp>], root: &mut Option<Sexp>, item: Sexp) -> Result<(), RouteError> {
    match stack.last_mut() {
        Some(top) => {
            top.push(item);
            Ok(())
        }
        None if root.is_none() => {
            *root = Some(item);
            Ok(())
        }
        None => Err(RouteError::Parse(
            "more than one top-level expression".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_string_quote_declaration_and_quoted_names() {
        let s = parse(r#"(pcb x (parser (string_quote ") (space_in_quoted_tokens on)) (net "A B" (pins U1-1)))"#)
            .unwrap();
        let net = s.child("net").unwrap();
        assert_eq!(net.args()[0].atom(), Some("A B"));
        let parser = s.child("parser").unwrap();
        assert_eq!(
            parser.child("string_quote").unwrap().args()[0].atom(),
            Some("\"")
        );
    }

    #[test]
    fn rejects_unbalanced_input() {
        assert!(parse("(a (b)").is_err());
        assert!(parse("(a))").is_err());
    }

    #[test]
    fn rejects_missing_string_quote_character() {
        for bad in [
            "(pcb x (parser (string_quote)))",
            "(pcb x (parser (string_quote   )))",
            "(pcb x (parser (string_quote ()))",
            "(pcb x (parser (string_quote",
            "string_quote",
            "string_quote   ",
        ] {
            let err = parse(bad).expect_err(&format!("expected parse error for {bad:?}"));
            assert!(
                matches!(&err, RouteError::Parse(msg) if msg.contains("string_quote")),
                "expected string_quote parse error for {bad:?}, got {err:?}"
            );
        }
    }
}
