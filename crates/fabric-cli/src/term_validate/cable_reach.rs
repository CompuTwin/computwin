use anyhow::{ensure, Context, Result};
use fabric_engine::model_store::StoredModel;

const CHECK: &str = "verify.CableLengthFeasibility";

pub(crate) fn check_saved_cable_reach(stored: &StoredModel) -> Result<Option<String>> {
    let Some(check) = crate::term_certificate::rederive_cable_reach(stored)? else {
        return Ok(None);
    };
    let expected = serde_json::to_value(check)?;
    let mut saved = stored
        .checks
        .iter()
        .filter(|row| row["check_name"] == CHECK);
    ensure!(
        saved
            .next()
            .context("the stored report omits verify.CableLengthFeasibility")?
            == &expected
            && saved.next().is_none(),
        "the stored check {CHECK} differs from the check recomputed from the saved terms"
    );
    Ok(Some(CHECK.to_owned()))
}
