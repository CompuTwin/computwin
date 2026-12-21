//! RT-ARCH-1009 law 2: the pattern automaton accepts exactly the paths Tcl's `lsearch -glob` and
//! `lsearch -regexp` accept (the flat evaluator's selection), on generated patterns and paths.
use fabric_verilog::constraints_pattern::Pattern;
use std::io::Write;
use std::process::Command;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[(self.next() % items.len() as u64) as usize]
    }
}

fn regexp_atom(r: &mut Rng, depth: u32) -> String {
    let atoms = [
        "a",
        "b",
        "0",
        "1",
        "/",
        r"\[",
        r"\]",
        ".",
        "[0-9]",
        "[ab]",
        "[^a]",
        r"\d",
        r"\w",
        "[[:alpha:]]",
        "x",
        r"\m",
        r"\M",
        r"\y",
        r"\Y",
        "(?=a)",
        "(?!1)",
        "(?=[ab]+/)",
        r"\A",
        r"\Z",
        "(?=a(?=b))",
        "(?!a(?!b))",
        r"\B",
        r"\x61",
        r"\u0062",
        r"\e",
        r"\n",
        "A",
        " ",
    ];
    if depth > 0 && r.next() % 4 == 0 {
        let inner = regexp(r, depth - 1);
        let other = regexp(r, depth - 1);
        return if r.next() % 2 == 0 {
            format!("({inner}|{other})")
        } else {
            format!("(?:{inner})")
        };
    }
    let a = r.pick(&atoms).to_string();
    let assertion =
        a.starts_with("(?") || [r"\m", r"\M", r"\y", r"\Y", r"\A", r"\Z"].contains(&a.as_str());
    let q = if assertion {
        ""
    } else {
        r.pick(&[
            "", "", "", "*", "+", "?", "{2}", "{1,2}", "{0,1}", "+?", "*?",
        ])
    };
    format!("{a}{q}")
}

fn regexp(r: &mut Rng, depth: u32) -> String {
    let n = 1 + r.next() % 4;
    let mut s: String = (0..n).map(|_| regexp_atom(r, depth)).collect();
    if depth == 2 {
        if r.next() % 2 == 0 {
            s.insert(0, '^');
        }
        if r.next() % 2 == 0 {
            s.push('$');
        }
        // The leading flags and directors of an ARE.
        let lead = r.pick(&[
            "", "", "", "(?i)", "(?x)", "(?n)", "(?p)", "(?w)", "(?s)", "(?b)", "(?ix)", "***:",
            "(?c)", "(?q)", "***=",
        ]);
        s.insert_str(0, lead);
    }
    s
}

fn glob(r: &mut Rng) -> String {
    let n = 1 + r.next() % 6;
    (0..n)
        .map(|_| {
            r.pick(&[
                "a", "b", "/", "*", "?", "[ab]", "[0-9]", r"\[", r"\]", r"\*", "0", "1", "[^a]",
            ])
        })
        .collect()
}

fn path(r: &mut Rng) -> String {
    let n = r.next() % 9;
    (0..n)
        .map(|_| r.pick(&["a", "b", "0", "1", "/", "[", "]", "x", "2", "\n", "A", " "]))
        .collect()
}

fn brace(s: &str) -> String {
    format!("{{{}}}", s)
}

#[test]
fn automaton_equals_tcl_lsearch() {
    let mut r = Rng(0x5eed);
    let paths: Vec<String> = (0..120).map(|_| path(&mut r)).collect();
    let mut cases: Vec<(bool, String)> = Vec::new();
    for _ in 0..400 {
        cases.push((true, regexp(&mut r, 2)));
    }
    for _ in 0..300 {
        cases.push((false, glob(&mut r)));
    }
    // The shapes the corpus uses.
    for p in [
        r"^DC/HALL/rows\[[0-9]+\]/row$",
        r"^(separate/planes|shared/chassis/sw)\[[0-9]+\]/(rack/)?switch$",
        r"^racks\[[0-9]+\]/p[12][12]/rack$",
    ] {
        cases.push((true, p.to_string()));
    }
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("law.tcl");
    let mut f = std::fs::File::create(&script).unwrap();
    // Paths and patterns hold no brace and no backslash before a brace, so brace quoting is exact
    // (patterns keep their backslashes, which brace quoting does not touch).
    writeln!(
        f,
        "set paths [list {}]",
        paths.iter().map(|p| brace(p)).collect::<Vec<_>>().join(" ")
    )
    .unwrap();
    for (i, (is_re, pat)) in cases.iter().enumerate() {
        let mode = if *is_re { "-regexp" } else { "-glob" };
        writeln!(
            f,
            "if {{[catch {{lsearch -all {mode} $paths {}}} hits]}} {{ puts \"{i} ERR\" }} else {{ puts \"{i} $hits\" }}",
            brace(pat)
        )
        .unwrap();
    }
    drop(f);
    let out = Command::new(tclsh()).arg(&script).output().expect("tclsh");
    let text = String::from_utf8(out.stdout).unwrap();
    let mut checked = 0;
    for line in text.lines() {
        let (i, rest) = line.split_once(' ').unwrap();
        let (is_re, pat) = &cases[i.parse::<usize>().unwrap()];
        if rest == "ERR" {
            continue;
        }
        let expect: Vec<usize> = rest
            .split(' ')
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().unwrap())
            .collect();
        let mut p = if *is_re {
            Pattern::regexp(pat)
        } else {
            Pattern::glob(pat)
        }
        .unwrap_or_else(|e| panic!("{pat}: {e}"));
        let got: Vec<usize> = (0..paths.len())
            .filter(|k| p.is_match(&paths[*k]))
            .collect();
        assert_eq!(
            got,
            expect,
            "{} {pat}",
            if *is_re { "regexp" } else { "glob" }
        );
        checked += 1;
    }
    assert!(checked > 500, "only {checked} cases ran");
}

/// The pinned Tcl 9.0.4 where the toolchain is installed, else the first `tclsh` on the PATH.
fn tclsh() -> std::path::PathBuf {
    let pinned = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join(".local/computwin-hdl/bin/tclsh");
    if pinned.exists() {
        pinned
    } else {
        "tclsh".into()
    }
}

/// A construct the automaton refuses is one the pinned tclsh refuses too, except the
/// back-reference, which tclsh accepts and the filter of a regular superset will carry (step 8).
#[test]
fn what_the_automaton_refuses_tcl_refuses_or_is_a_back_reference() {
    let refused = [r"(?<=a)b", r"(?<!a)b", r"a(?i)b", "*a", r"(a)\1"];
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("refuse.tcl");
    let mut text = String::new();
    for (i, p) in refused.iter().enumerate() {
        text.push_str(&format!("puts \"{i} [catch {{regexp {{{p}}} abab}}]\"\n"));
    }
    std::fs::write(&script, text).unwrap();
    let out = Command::new(tclsh()).arg(&script).output().unwrap();
    for (line, p) in String::from_utf8(out.stdout).unwrap().lines().zip(refused) {
        assert!(Pattern::regexp(p).is_err(), "{p}");
        let tcl_refuses = line.ends_with(" 1");
        assert!(
            tcl_refuses || p.contains(r"\1"),
            "tclsh accepts {p}: {line}"
        );
    }
}
