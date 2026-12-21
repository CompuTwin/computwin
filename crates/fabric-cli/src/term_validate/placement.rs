use anyhow::{ensure, Result};
use fabric_engine::{build::design_rows::saved_placement_row, model_store::StoredModel};
use fabric_verify::placement_diagnostics::word_rack_placement_coverage;

const CHECK: &str = "verify.RackPlacementCoverage";

pub(crate) fn check_saved_placement(stored: &StoredModel) -> Result<Option<String>> {
    let Ok(summary) = saved_placement_row(stored)? else {
        return Ok(None);
    };
    let expected = word_rack_placement_coverage(&summary)
        .map(serde_json::to_value)
        .transpose()?;
    let mut saved = stored
        .checks
        .iter()
        .filter(|row| row["check_name"] == CHECK);
    ensure!(
        saved.next() == expected.as_ref() && saved.next().is_none(),
        "the stored check {CHECK} differs from the check recomputed from the saved terms"
    );
    Ok(expected.is_some().then(|| CHECK.to_owned()))
}
