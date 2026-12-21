//! Lexer and preprocessor for the structural Verilog subset (RT-ARCH-814 step 2).
//!
//! Handles comments, `` `define `` (object-like, one or several lines), `` `include ``,
//! `` `ifdef/`ifndef/`else/`endif/`undef ``, `` `timescale `` (ignored) and macro use. Tokens keep
//! the line and column Yosys prints (columns count characters from 1, the end column is one past
//! the last character). Tokens that come out of a macro take the location of the macro use.
use crate::terms::Span;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TK {
    Ident,
    Num,
    Str,
    Sym,
}
#[derive(Debug, Clone)]
pub struct Tok {
    pub kind: TK,
    pub text: String,
    pub span: Span,
}

/// Preprocessor state shared across the files of one design, as Yosys shares it across reads.
pub struct Pre {
    pub defines: HashMap<String, String>,
    /// (directory to read, directory name to print in `src`).
    pub include_dirs: Vec<(PathBuf, PathBuf)>,
    /// Printed file names; a [`Span`]'s `file` indexes it.
    pub files: Vec<String>,
    /// Every file read, with its real path (includes too), in read order.
    pub read: Vec<PathBuf>,
    depth: usize,
}

impl Pre {
    pub fn new(include_dirs: Vec<(PathBuf, PathBuf)>) -> Self {
        Self {
            defines: HashMap::new(),
            include_dirs,
            files: Vec::new(),
            read: Vec::new(),
            depth: 0,
        }
    }

    pub fn file_index(&mut self, name: &str) -> u32 {
        if let Some(i) = self.files.iter().position(|f| f == name) {
            return i as u32;
        }
        self.files.push(name.to_owned());
        (self.files.len() - 1) as u32
    }

    /// Lex one source file (and what it includes) into tokens.
    pub fn lex_file(&mut self, path: &Path) -> Result<Vec<Tok>, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let file = self.file_index(&path.to_string_lossy());
        self.read.push(path.to_path_buf());
        let mut out = Vec::new();
        let mut cond = Vec::new();
        self.lex_text(&text, file, path.parent(), &mut out, &mut cond, None)?;
        if !cond.is_empty() {
            return Err("unterminated conditional compilation".into());
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn lex_text(
        &mut self,
        text: &str,
        file: u32,
        dir: Option<&Path>,
        out: &mut Vec<Tok>,
        cond: &mut Vec<(bool, bool)>,
        site: Option<Span>,
    ) -> Result<(), String> {
        self.depth += 1;
        if self.depth > 64 {
            return Err("preprocessor nesting too deep".into());
        }
        let chars: Vec<char> = text.chars().collect();
        let (mut i, mut line, mut col) = (0usize, 1u32, 1u32);
        let n = chars.len();
        let active = |cond: &Vec<(bool, bool)>| cond.iter().all(|(a, _)| *a);
        while i < n {
            let c = chars[i];
            if c == '\n' {
                i += 1;
                line += 1;
                col = 1;
                continue;
            }
            if c.is_whitespace() {
                i += 1;
                col += 1;
                continue;
            }
            if c == '/' && i + 1 < n && chars[i + 1] == '/' {
                while i < n && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            if c == '/' && i + 1 < n && chars[i + 1] == '*' {
                i += 2;
                col += 2;
                while i < n && !(chars[i] == '*' && i + 1 < n && chars[i + 1] == '/') {
                    if chars[i] == '\n' {
                        line += 1;
                        col = 1;
                    } else {
                        col += 1;
                    }
                    i += 1;
                }
                if i >= n {
                    return Err("unterminated block comment".into());
                }
                i += 2;
                col += 2;
                continue;
            }
            let start_col = col;
            let here = |end_col: u32, line: u32| Span {
                file,
                l1: line,
                c1: start_col,
                l2: line,
                c2: end_col,
            };
            let span_of =
                |len: usize, line: u32| site.unwrap_or_else(|| here(start_col + len as u32, line));
            if c == '`' {
                let mut j = i + 1;
                while j < n && (chars[j].is_alphanumeric() || chars[j] == '_') {
                    j += 1;
                }
                let name: String = chars[i + 1..j].iter().collect();
                let directive_line = line;
                match name.as_str() {
                    "define" => {
                        // NAME, then the rest of the line (and continuation lines).
                        let mut k = j;
                        while k < n && (chars[k] == ' ' || chars[k] == '\t') {
                            k += 1;
                        }
                        let ns = k;
                        while k < n && (chars[k].is_alphanumeric() || chars[k] == '_') {
                            k += 1;
                        }
                        let macro_name: String = chars[ns..k].iter().collect();
                        if k < n && chars[k] == '(' {
                            return Err(format!("macro with arguments `{macro_name}`"));
                        }
                        let (body, next_k) =
                            scan_directive_body(&chars, k, &mut line, &mut col, true)?;
                        if active(cond) {
                            self.defines.insert(macro_name, body);
                        }
                        i = next_k;
                        continue;
                    }
                    "undef" | "ifdef" | "ifndef" | "include" | "timescale" | "else" | "endif"
                    | "elsif" | "default_nettype" | "resetall" => {
                        let (arg, next_k) =
                            scan_directive_body(&chars, j, &mut line, &mut col, false)?;
                        match name.as_str() {
                            "ifdef" | "ifndef" => {
                                let defined = self.defines.contains_key(arg.as_str());
                                let on = if name == "ifdef" { defined } else { !defined };
                                cond.push((on, false));
                            }
                            "elsif" => return Err("`elsif".into()),
                            "else" => {
                                let top = cond.last_mut().ok_or("`else without `ifdef")?;
                                if top.1 {
                                    return Err("duplicate `else".into());
                                }
                                top.0 = !top.0;
                                top.1 = true;
                            }
                            "endif" => {
                                cond.pop().ok_or("`endif without `ifdef")?;
                            }
                            "undef" => {
                                if active(cond) {
                                    self.defines.remove(arg.as_str());
                                }
                            }
                            "include" => {
                                if active(cond) {
                                    let target = arg.trim_matches('"').to_owned();
                                    let mut found = None;
                                    if let Some(d) = dir {
                                        let p = d.join(&target);
                                        if p.is_file() {
                                            found = Some((p.clone(), p));
                                        }
                                    }
                                    if found.is_none() {
                                        for (read, shown) in &self.include_dirs {
                                            let p = read.join(&target);
                                            if p.is_file() {
                                                found = Some((p, shown.join(&target)));
                                                break;
                                            }
                                        }
                                    }
                                    let (read, shown) =
                                        found.ok_or_else(|| format!("cannot include {target}"))?;
                                    let sub = std::fs::read_to_string(&read)
                                        .map_err(|e| format!("{}: {e}", read.display()))?;
                                    let sub_file = self.file_index(&shown.to_string_lossy());
                                    self.read.push(read.clone());
                                    let mut sub_cond = Vec::new();
                                    self.lex_text(
                                        &sub,
                                        sub_file,
                                        read.parent(),
                                        out,
                                        &mut sub_cond,
                                        None,
                                    )?;
                                }
                            }
                            _ => {}
                        }
                        i = next_k;
                        continue;
                    }
                    _ => {
                        if !active(cond) {
                            i = j;
                            continue;
                        }
                        let body = self
                            .defines
                            .get(&name)
                            .cloned()
                            .ok_or_else(|| format!("undefined macro `{name}"))?;
                        let used = site.unwrap_or(Span {
                            file,
                            l1: directive_line,
                            c1: start_col,
                            l2: directive_line,
                            c2: start_col + (j - i) as u32,
                        });
                        let mut sub_cond = Vec::new();
                        self.lex_text(&body, file, dir, out, &mut sub_cond, Some(used))?;
                        col += (j - i) as u32;
                        i = j;
                        continue;
                    }
                }
            }
            if !active(cond) {
                i += 1;
                col += 1;
                continue;
            }
            if c.is_alphabetic() || c == '_' || c == '$' {
                let mut j = i;
                while j < n && (chars[j].is_alphanumeric() || chars[j] == '_' || chars[j] == '$') {
                    j += 1;
                }
                let text: String = chars[i..j].iter().collect();
                let len = j - i;
                out.push(Tok {
                    kind: TK::Ident,
                    text,
                    span: span_of(len, line),
                });
                col += len as u32;
                i = j;
                continue;
            }
            if c.is_ascii_digit() || (c == '\'' && i + 1 < n && is_base_char(&chars, i + 1)) {
                let mut j = i;
                while j < n && (chars[j].is_ascii_digit() || chars[j] == '_') {
                    j += 1;
                }
                // optional spaces before the base are not used in the corpus
                if j < n && chars[j] == '\'' && j + 1 < n && is_base_char(&chars, j + 1) {
                    j += 1;
                    if chars[j] == 's' || chars[j] == 'S' {
                        j += 1;
                    }
                    j += 1; // base letter
                    while j < n
                        && (chars[j].is_ascii_alphanumeric() || chars[j] == '_' || chars[j] == '?')
                    {
                        j += 1;
                    }
                }
                let text: String = chars[i..j].iter().collect();
                let len = j - i;
                out.push(Tok {
                    kind: TK::Num,
                    text,
                    span: span_of(len, line),
                });
                col += len as u32;
                i = j;
                continue;
            }
            if c == '"' {
                let mut j = i + 1;
                let mut s = String::new();
                while j < n && chars[j] != '"' {
                    if chars[j] == '\\' && j + 1 < n {
                        j += 1;
                        s.push(match chars[j] {
                            'n' => '\n',
                            't' => '\t',
                            other => other,
                        });
                    } else {
                        s.push(chars[j]);
                    }
                    j += 1;
                }
                if j >= n {
                    return Err("unterminated string literal".into());
                }
                j += 1;
                let len = j - i;
                out.push(Tok {
                    kind: TK::Str,
                    text: s,
                    span: span_of(len, line),
                });
                col += len as u32;
                i = j;
                continue;
            }
            // symbols, longest first
            const SYMS: [&str; 20] = [
                "<<<", ">>>", "===", "!==", "&&", "||", "==", "!=", "<=", ">=", "<<", ">>", "+:",
                "-:", "(*", "*)", "~^", "^~", "**", "->",
            ];
            let mut matched = None;
            for s in SYMS {
                let sc: Vec<char> = s.chars().collect();
                if i + sc.len() <= n && chars[i..i + sc.len()] == sc[..] {
                    matched = Some(s);
                    break;
                }
            }
            let text = match matched {
                Some(s) => s.to_owned(),
                None => c.to_string(),
            };
            let len = text.chars().count();
            out.push(Tok {
                kind: TK::Sym,
                text,
                span: span_of(len, line),
            });
            col += len as u32;
            i += len;
        }
        self.depth -= 1;
        Ok(())
    }
}

fn scan_directive_body(
    chars: &[char],
    start: usize,
    line: &mut u32,
    col: &mut u32,
    allow_continuations: bool,
) -> Result<(String, usize), String> {
    let n = chars.len();
    let mut k = start;
    let mut out = String::new();
    let mut in_str = false;
    while k < n && chars[k] != '\n' {
        if allow_continuations && chars[k] == '\\' {
            if k + 1 < n && chars[k + 1] == '\n' {
                out.push('\n');
                k += 2;
                *line += 1;
                *col = 1;
                continue;
            }
            if k + 2 < n && chars[k + 1] == '\r' && chars[k + 2] == '\n' {
                out.push('\n');
                k += 3;
                *line += 1;
                *col = 1;
                continue;
            }
        }
        if in_str {
            if chars[k] == '\\'
                && k + 1 < n
                && chars[k + 1] != '\n'
                && !(chars[k + 1] == '\r' && k + 2 < n && chars[k + 2] == '\n')
            {
                out.push(chars[k]);
                out.push(chars[k + 1]);
                k += 2;
                continue;
            }
            if chars[k] == '"' {
                in_str = false;
            }
            out.push(chars[k]);
            k += 1;
            continue;
        }
        if chars[k] == '"' {
            in_str = true;
            out.push('"');
            k += 1;
            continue;
        }
        if chars[k] == '/' && k + 1 < n && chars[k + 1] == '/' {
            while k < n && chars[k] != '\n' {
                k += 1;
            }
            break;
        }
        if chars[k] == '/' && k + 1 < n && chars[k + 1] == '*' {
            k += 2;
            while k < n && !(chars[k] == '*' && k + 1 < n && chars[k + 1] == '/') {
                if chars[k] == '\n' {
                    *line += 1;
                    *col = 1;
                }
                k += 1;
            }
            if k >= n {
                return Err("unterminated block comment".into());
            }
            k += 2;
            out.push(' ');
            continue;
        }
        out.push(chars[k]);
        k += 1;
    }
    Ok((out.trim().to_owned(), k))
}

fn is_base_char(chars: &[char], i: usize) -> bool {
    let mut k = i;
    if k < chars.len() && (chars[k] == 's' || chars[k] == 'S') {
        k += 1;
    }
    k < chars.len() && matches!(chars[k], 'b' | 'B' | 'o' | 'O' | 'd' | 'D' | 'h' | 'H')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex_str(text: &str) -> Result<Vec<Tok>, String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.v");
        std::fs::write(&path, text).unwrap();
        Pre::new(vec![]).lex_file(&path)
    }

    #[test]
    fn rejects_duplicate_else() {
        let err =
            lex_str("`ifdef A\nwire a;\n`else\nwire b;\n`else\nwire c;\n`endif\n").unwrap_err();
        assert!(err.contains("else"), "{err}");
    }

    #[test]
    fn preserves_comment_tokens_inside_directive_strings() {
        let toks = lex_str("`define URL \"http://a//b/*c*/\" // trailing\nlocalparam S = `URL;\n")
            .unwrap();
        let str_tok = toks.iter().find(|t| t.kind == TK::Str).unwrap();
        assert_eq!(str_tok.text, "http://a//b/*c*/");

        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("sub/*inc*")).unwrap();
        std::fs::write(
            dir.path().join("sub/*inc*/inc.vh"),
            "`define INC 7 // cmt\n",
        )
        .unwrap();
        let main = dir.path().join("main.v");
        std::fs::write(
            &main,
            "`include \"sub///*inc*/inc.vh\" // trailing\nlocalparam K = `INC;\n",
        )
        .unwrap();
        let toks = Pre::new(vec![]).lex_file(&main).unwrap();
        assert!(toks.iter().any(|t| t.kind == TK::Num && t.text == "7"));
    }

    #[test]
    fn supports_crlf_line_continuation_in_define() {
        let toks = lex_str("`define SUM 1 + \\\r\n  2\r\nlocalparam K = `SUM;\r\n").unwrap();
        let nums: Vec<&str> = toks
            .iter()
            .filter(|t| t.kind == TK::Num)
            .map(|t| t.text.as_str())
            .collect();
        assert_eq!(nums, ["1", "2"]);
    }

    #[test]
    fn rejects_unterminated_string_and_block_comment_at_eof() {
        assert!(lex_str("module t; localparam S = \"unterminated").is_err());
        assert!(lex_str("module t; /* unterminated").is_err());
    }
}
