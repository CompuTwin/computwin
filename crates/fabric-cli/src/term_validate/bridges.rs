use anyhow::Result;
use fabric_engine::model_store::StoredModel;

pub(crate) fn check_saved_bridges_and_isolation(stored: &StoredModel) -> Result<Vec<String>> {
    let (bridge, isolation) = crate::term_certificate::rederive_bridges_and_isolation(stored)?;
    let mut checked = Vec::new();
    if let Some(check) = bridge {
        let name = check.check_name().to_owned();
        super::compare_saved_check(stored, &name, vec![check])?;
        checked.push(name);
    }
    if !isolation.is_empty() {
        let name = fabric_verify::producer_checks::ISOLATION_INDEPENDENCE_CHECK.name();
        super::compare_saved_check(stored, name, isolation)?;
        checked.push(name.into());
    }
    Ok(checked)
}
