//! Consolidated integration tests (integration): one binary instead of 6.
//! Each former test file is a module, so test names are `<file>::<test>`.

mod architecture_boundary;
mod bom_currency_tests;
mod complete_desired_history;
mod delta_key_tests;
mod price_ingestion_strictness;
mod strict_documents;

pub(crate) mod term_fixture {
    use anyhow::Result;
    use fabric_workspace::{
        register_term_model_reader, DesiredState, SharedTermModel, TermModel, TermRead,
    };
    use serde_json::json;
    use std::fs;
    use std::path::Path;

    fn reader(path: &Path, seal: &[u8], _reader: &str) -> Result<TermRead> {
        use fabric_engine::model_store::{physical, Seal};
        let seal = Seal::from_json(seal)?;
        let db = physical::open_sealed(path, &seal)?;
        let stored = std::sync::Arc::new(physical::load_primary(&db)?);
        Ok(TermRead {
            model: SharedTermModel::new(stored.clone()),
            checks: stored.checks.clone(),
            ranges: std::sync::Arc::new(|_, _| Ok(None)),
            points: std::sync::Arc::new(|_, _| Ok(None)),
            seal: seal.to_json()?,
            sha256: seal.sha256,
        })
    }

    pub(crate) fn term(name: &str, nodes: usize) -> DesiredState {
        register_term_model_reader(reader);
        use fabric_engine::model_store::{physical, MODEL_FILE, SEAL_FILE};
        use fabric_model::optical::ConstraintMode;

        let project = tempfile::tempdir().unwrap();
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [{
                "id": "fixture.rack.v1",
                "revision": "1",
                "kind": "rack",
                "source": {
                    "title": "Illustrative workspace test fixture; no vendor facts",
                    "reference": "fixture",
                    "revision": "1",
                },
                "facts": {
                    "rack_units": {
                        "value": { "literal": 42 },
                        "unit": "rack_units",
                    },
                },
                "modes": [{
                    "id": "ethernet",
                    "protocol": "ethernet",
                    "rate_bps": { "literal": 100_000_000_000u64 },
                    "lanes": { "literal": 1 },
                }],
            }],
        });
        let manifest = json!({
            "format": "computwin.design.v1",
            "top": name,
            "sources": ["design.v"],
            "specifications": ["specifications.json"],
        });
        let mut verilog =
            String::from("(* blackbox, rt_spec = \"fixture.rack.v1\" *)\nmodule node; endmodule\n");
        verilog.push_str(&format!("module {name};\n"));
        for index in 0..nodes {
            verilog.push_str(&format!("    node n{index}();\n"));
        }
        verilog.push_str("endmodule\n");
        fs::write(
            project.path().join("specifications.json"),
            serde_json::to_vec(&specs).unwrap(),
        )
        .unwrap();
        fs::write(
            project.path().join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let entry = project.path().join("design.v");
        fs::write(&entry, verilog).unwrap();
        let archive = tempfile::tempdir().unwrap();
        physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false).unwrap();
        let file = fs::read(archive.path().join(MODEL_FILE)).unwrap();
        let seal = fs::read(archive.path().join(SEAL_FILE)).unwrap();
        DesiredState::TermModel(TermModel::from_bytes(file, &seal, "test").unwrap())
    }
}
