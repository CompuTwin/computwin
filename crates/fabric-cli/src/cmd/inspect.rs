use super::*;

pub(crate) fn cmd_inspect_power_budget(input: &Path, scope: &str, limit: usize) -> Result<()> {
    let dir = if input
        .file_name()
        .is_some_and(|name| name == crate::term_graph::MODEL_FILE)
    {
        input.parent().unwrap_or(Path::new("."))
    } else {
        anyhow::ensure!(
            crate::term_graph::is_sealed_term_model(input),
            "inspect --power-budget expects a sealed term model"
        );
        input
    };
    let (stored, _) = crate::term_graph::load_for_inspect(dir)?;
    let budget = fabric_engine::build::power_membership::exact_budget(&stored, scope, limit)?;
    println!("{}", serde_json::to_string_pretty(&budget)?);
    Ok(())
}

/// Inspect engine output without parsing HDL in the consuming client.
pub(crate) fn cmd_inspect(input: &Path) -> Result<()> {
    if let Some(directory) = crate::term_graph::explicit_term_model_dir(input)
        .or_else(|| crate::term_graph::is_sealed_term_model(input).then_some(input))
    {
        return inspect_sealed_model(directory, input);
    }
    anyhow::ensure!(
        is_verilog_project(input),
        "inspect expects design.v, design.json, a built graph directory, or a sealed model.sqlite"
    );
    let scratch = tempfile::tempdir()?;
    let staged = scratch.path();
    if let Err(error) =
        crate::snapshot_compiler::build_archive(input, staged, Default::default(), false)
    {
        if let Some(failed) = error.downcast_ref::<crate::snapshot_compiler::FailedChecks>() {
            anyhow::bail!(
                "system model failed native validation: {}",
                summarize_failed_report(&failed.checks.report)
            );
        }
        return Err(error);
    }
    inspect_sealed_model(staged, staged)
}

fn inspect_sealed_model(directory: &Path, input: &Path) -> Result<()> {
    use fabric_engine::model_store::physical;
    use std::io::Write;
    let (seal, (stored, certificate)) =
        crate::term_graph::verify_model_pair_with(directory, "inspect", |path, seal| {
            let checked = claims_checked(input, seal)?;
            let certificate = checked.then(|| read_certificate(directory)).transpose()?;
            let db = physical::open_sealed(path, seal)?;
            let stored = physical::load_with_graph_if(&db, |stored| {
                checked || crate::survivability::requested(stored)
            })?;
            Ok((stored, certificate))
        })?;
    if let Some(certificate) = certificate {
        admit_certificate(directory, &seal, &certificate, &stored, None)?;
    }
    let proofs = crate::survivability::inspect(directory, &stored, &seal)?;
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    crate::term_graph::write_inspect(&stored, &seal, proofs, &mut out)?;
    out.flush()?;
    Ok(())
}

/// Re-indent compact JSON (no whitespace outside strings, as `serde_json`
/// writes it) exactly as `serde_json`'s pretty formatter would.
#[cfg(test)]
fn write_pretty_json(compact: &[u8], out: &mut impl std::io::Write) -> Result<()> {
    fn newline(out: &mut impl std::io::Write, depth: usize) -> std::io::Result<()> {
        out.write_all(b"\n")?;
        for _ in 0..depth {
            out.write_all(b"  ")?;
        }
        Ok(())
    }
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut run = 0;
    let mut i = 0;
    while i < compact.len() {
        let byte = compact[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match byte {
            b'"' => {
                in_string = true;
                i += 1;
                continue;
            }
            b'{' | b'[' | b'}' | b']' | b',' | b':' => {}
            b' ' | b'\n' | b'\r' | b'\t' => anyhow::bail!("pretty printing expects compact JSON"),
            _ => {
                i += 1;
                continue;
            }
        }
        out.write_all(&compact[run..i])?;
        match byte {
            b'{' | b'[' => {
                let close = if byte == b'{' { b'}' } else { b']' };
                if compact.get(i + 1) == Some(&close) {
                    out.write_all(&[byte, close])?;
                    i += 1;
                } else {
                    out.write_all(&[byte])?;
                    depth += 1;
                    newline(out, depth)?;
                }
            }
            b'}' | b']' => {
                depth = depth
                    .checked_sub(1)
                    .context("unbalanced JSON while pretty printing")?;
                newline(out, depth)?;
                out.write_all(&[byte])?;
            }
            b',' => {
                out.write_all(b",")?;
                newline(out, depth)?;
            }
            _ => out.write_all(b": ")?,
        }
        i += 1;
        run = i;
    }
    out.write_all(&compact[run..])?;
    anyhow::ensure!(
        depth == 0 && !in_string,
        "unbalanced JSON while pretty printing"
    );
    Ok(())
}

#[cfg(test)]
mod pretty_json_tests {
    use super::write_pretty_json;
    use serde_json::json;

    #[test]
    fn matches_serde_json_pretty_output() {
        for value in [
            json!({}),
            json!([]),
            json!("a\\\"b{[,:]}\u{1}é"),
            json!(-1.5e-7),
            json!({"a": [], "b": {}, "c": [1, {"d": null, "e": [true, false]}], "f": "x:y,{z}"}),
            json!([[[]], [{}], {"k": [[1, 2], []]}]),
        ] {
            let mut out = Vec::new();
            write_pretty_json(&serde_json::to_vec(&value).unwrap(), &mut out).unwrap();
            assert_eq!(
                String::from_utf8(out).unwrap(),
                serde_json::to_string_pretty(&value).unwrap()
            );
        }
    }

    /// Coverage (RT-ARCH-771): seeded generated values, including escaped
    /// and non-ASCII strings, integers, floats and empty containers.
    #[test]
    fn matches_serde_pretty_on_generated_values() {
        struct XorShift(u64);
        impl XorShift {
            fn next(&mut self) -> u64 {
                self.0 ^= self.0 << 13;
                self.0 ^= self.0 >> 7;
                self.0 ^= self.0 << 17;
                self.0
            }
            fn below(&mut self, bound: u64) -> u64 {
                self.next() % bound
            }
        }
        fn text(rng: &mut XorShift) -> String {
            const PIECES: [&str; 12] = [
                "a",
                "Z",
                "\\",
                "\"",
                "\n",
                "\t",
                "\u{1}",
                "{",
                "]",
                ",:",
                "é",
                "\u{1F600}",
            ];
            (0..rng.below(6))
                .map(|_| PIECES[rng.below(PIECES.len() as u64) as usize])
                .collect()
        }
        fn value(rng: &mut XorShift, depth: u32) -> serde_json::Value {
            let kinds = if depth >= 4 { 6 } else { 8 };
            match rng.below(kinds) {
                0 => serde_json::Value::Null,
                1 => serde_json::Value::Bool(rng.below(2) == 1),
                2 => json!(rng.next() as i64),
                3 => json!(rng.below(1000)),
                4 => json!((rng.next() % 1_000_000) as f64 / 7.0 - 5000.0),
                5 => serde_json::Value::String(text(rng)),
                6 => (0..rng.below(4))
                    .map(|_| value(rng, depth + 1))
                    .collect::<Vec<_>>()
                    .into(),
                _ => (0..rng.below(4))
                    .map(|_| (text(rng), value(rng, depth + 1)))
                    .collect::<serde_json::Map<_, _>>()
                    .into(),
            }
        }
        let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
        for _ in 0..2_000 {
            let value = value(&mut rng, 0);
            let mut out = Vec::new();
            write_pretty_json(&serde_json::to_vec(&value).unwrap(), &mut out).unwrap();
            assert_eq!(
                String::from_utf8(out).unwrap(),
                serde_json::to_string_pretty(&value).unwrap(),
                "{value}"
            );
        }
    }

    #[test]
    fn rejects_whitespace_and_unbalanced_input() {
        let mut out = Vec::new();
        assert!(write_pretty_json(b"{\"a\": 1}", &mut out).is_err());
        assert!(write_pretty_json(b"{\"a\":[1}", &mut Vec::new()).is_err());
        assert!(write_pretty_json(b"[1]]", &mut Vec::new()).is_err());
    }
}
