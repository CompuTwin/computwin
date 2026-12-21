//! Verify the independently published CLI model before using it for the engine's
//! deterministic second-build comparison (RT-ARCH-1206).

use anyhow::{ensure, Context, Result};
use fabric_engine::model_store::{self, Seal};
use std::path::Path;

pub const CLI_AGAIN_DIRECTORY: &str = "COMPUTWIN_2GW_CLI_AGAIN_DIRECTORY";
pub const ENGINE_TEST: &str = "hyperscale_2gw_full_scale_matches_its_source";

pub fn verify_again(engine_db: &Path, engine_seal: &Seal, candidate: &Path) -> Result<Seal> {
    let oracle_db = model_store::physical::open_sealed(engine_db, engine_seal)
        .context("verify the original engine model")?;
    let oracle = model_store::physical::load_primary(&oracle_db)?;
    let seal_path = candidate.join("trust/model.sqlite.json");
    let seal = Seal::from_json(&std::fs::read(&seal_path).context("read the CLI handoff seal")?)?;
    let path = candidate.join("model.sqlite");
    let actual_db = model_store::physical::open_sealed(&path, &seal)
        .context("verify the CLI handoff model against its seal")?;
    let actual = model_store::physical::load_primary(&actual_db)?;
    ensure!(
        actual.model == oracle.model,
        "the CLI handoff normalized physical model differs from the independent engine build"
    );
    ensure!(
        actual.checks == oracle.checks,
        "the CLI handoff report differs from the independent engine build"
    );
    ensure!(
        actual.optical_budgets()? == oracle.optical_budgets()?
            && actual.latency_bounds()? == oracle.latency_bounds()?,
        "the CLI handoff engineering assessments differ from the independent engine build"
    );
    ensure!(
        seal.model_id == engine_seal.model_id,
        "the CLI handoff model id differs from the independent engine build"
    );
    ensure!(
        seal.sha256 == engine_seal.sha256,
        "the CLI handoff file SHA-256 differs from the independent engine build"
    );
    Ok(seal)
}

pub fn receipt(seal: &Seal) -> String {
    format!(
        "verified CLI 2GW handoff: {} {}",
        seal.model_id, seal.sha256
    )
}
