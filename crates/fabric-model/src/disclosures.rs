//! What a producer accepted beside its checks (RT-ARCH-765): isolation
//! plane contract findings accepted with `RT_CONTRACT_SEVERITY warning` and the power
//! budget verdicts. Source validate builds it from the compiled design, and
//! built-graph validate, target and session surfaces read it from the
//! persisted model's metadata, so every surface reports the same rows.
use serde::Serialize;
use serde_json::{Map, Value};

use crate::isolation::{ContractRecord, IsolationFinding, ISOLATION_FINDINGS_ENCODING};
use crate::power::{PowerBudgetAssessment, PowerBudgetDisclosure};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ProducerDisclosures {
    /// Declared plane contracts (`create_contract` names), sorted and unique, so a design
    /// whose contracts all hold reports that visibly.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub isolation_contracts: Vec<String>,
    /// The network domains the planes of each contract that judges disjointness are derived
    /// from: a short between declared domains that one of these sets covers is the shared risk
    /// that contract accepts (RT-ARCH-812).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub contract_domains: Vec<ContractDomains>,
    pub isolation_findings: Vec<IsolationFinding>,
    /// The verdict facts of each declared contract (single-element cuts and the like), which the
    /// graph checks judge their single points of failure against (RT-ARCH-742, slice B).
    #[serde(skip)]
    pub plane_contracts: Vec<ContractRecord>,
    pub power_budgets: Vec<PowerBudgetDisclosure>,
}

/// The domains a contract's derived planes cover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContractDomains {
    pub contract: String,
    pub domains: Vec<String>,
}

impl ProducerDisclosures {
    pub fn is_empty(&self) -> bool {
        self.isolation_contracts.is_empty()
            && self.isolation_findings.is_empty()
            && self.power_budgets.is_empty()
    }

    /// A strict typed read of `isolation_constraints.findings`,
    /// `power_budgets.assessments` and the declared contracts in
    /// `constraints.contracts` from persisted producer metadata, and of
    /// nothing else. Findings are accepted only under the
    /// [`ISOLATION_FINDINGS_ENCODING`] token, and a budget over its cap is
    /// rejected. This checks shape, not provenance: a process that has not
    /// admitted the metadata through the registered native validator (which
    /// recomputes both from the captured model) reads them unverified.
    pub fn from_metadata(metadata: &Map<String, Value>) -> anyhow::Result<Self> {
        Self::from_fields(
            metadata.get("isolation_encoding"),
            metadata.get("isolation_constraints"),
            metadata.get("power_budgets"),
            metadata.get("constraints"),
        )
    }

    /// Read the same disclosures from existing metadata fields without copying the source map.
    pub fn from_fields(
        isolation_encoding: Option<&Value>,
        isolation: Option<&Value>,
        power: Option<&Value>,
        constraints: Option<&Value>,
    ) -> anyhow::Result<Self> {
        let token = isolation_encoding
            .map(|token| {
                token
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("isolation_encoding is not a string"))
            })
            .transpose()?;
        if let Some(token) = token {
            anyhow::ensure!(
                token == ISOLATION_FINDINGS_ENCODING,
                "unsupported isolation_encoding {token}; expected {ISOLATION_FINDINGS_ENCODING}"
            );
        }
        let isolation_findings: Vec<IsolationFinding> =
            subkey(isolation, "isolation_constraints", "findings")?;
        anyhow::ensure!(
            isolation_findings.is_empty() || token.is_some(),
            "persisted isolation findings require isolation_encoding {ISOLATION_FINDINGS_ENCODING}"
        );
        let plane_contracts: Vec<ContractRecord> =
            subkey(isolation, "isolation_constraints", "contracts")?;
        let assessments: Vec<PowerBudgetAssessment> =
            subkey(power, "power_budgets", "assessments")?;
        let power_budgets = assessments
            .iter()
            .map(PowerBudgetDisclosure::assess)
            .collect::<anyhow::Result<_>>()?;
        let mut isolation_contracts = isolation_contracts(constraints)?;
        if constraints.is_none() {
            // Native term producers persist decided contract records directly.
            isolation_contracts.extend(plane_contracts.iter().map(|row| row.contract.clone()));
            isolation_contracts.sort_unstable();
            isolation_contracts.dedup();
        }
        let contract_domains = contract_domains(constraints)?;
        Ok(Self {
            isolation_contracts,
            contract_domains,
            isolation_findings,
            plane_contracts,
            power_budgets,
        })
    }
}

/// The declared plane contract names in the persisted constraint set, sorted.
fn isolation_contracts(constraints: Option<&Value>) -> anyhow::Result<Vec<String>> {
    let Some(constraints) = constraints else {
        return Ok(Vec::new());
    };
    let constraints = constraints
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("persisted constraints is not an object"))?;
    match constraints.get("contracts") {
        None => Ok(Vec::new()),
        Some(contracts) => Ok(contracts
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("persisted constraints.contracts is not an object"))?
            .keys()
            .cloned()
            .collect()),
    }
}

/// The domains of the derived planes of each contract that judges disjointness, read from the
/// persisted obligations.
fn contract_domains(constraints: Option<&Value>) -> anyhow::Result<Vec<ContractDomains>> {
    let obligations: Vec<Map<String, Value>> = subkey(constraints, "constraints", "obligations")?;
    let text = |obligation: &Map<String, Value>, key: &str| -> anyhow::Result<String> {
        Ok(obligation
            .get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("persisted obligation {key} is not text"))?
            .to_owned())
    };
    let list = |obligation: &Map<String, Value>| -> anyhow::Result<Vec<String>> {
        obligation
            .get("value")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("persisted obligation value is not a list"))?
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| anyhow::anyhow!("persisted obligation value is not text"))
            })
            .collect()
    };
    let mut plane_domain = std::collections::BTreeMap::new();
    let mut contract_planes = std::collections::BTreeMap::new();
    let mut judges = std::collections::BTreeSet::new();
    for obligation in &obligations {
        match obligation.get("property").and_then(Value::as_str) {
            Some("PlaneFromDomain") => {
                plane_domain.insert(text(obligation, "target")?, text(obligation, "value")?);
            }
            Some("ContractPlanes") => {
                contract_planes.insert(text(obligation, "target")?, list(obligation)?);
            }
            Some("ContractDisjoint") if !list(obligation)?.is_empty() => {
                judges.insert(text(obligation, "target")?);
            }
            _ => {}
        }
    }
    Ok(contract_planes
        .into_iter()
        .filter(|(contract, _)| judges.contains(contract))
        .map(|(contract, planes)| ContractDomains {
            contract,
            domains: planes
                .iter()
                .filter_map(|plane| plane_domain.get(plane).cloned())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect(),
        })
        .filter(|entry| !entry.domains.is_empty())
        .collect())
}

/// A field in a persisted metadata section as a typed list.
fn subkey<T: serde::de::DeserializeOwned>(
    section: Option<&Value>,
    outer: &str,
    inner: &str,
) -> anyhow::Result<Vec<T>> {
    let Some(section) = section else {
        return Ok(Vec::new());
    };
    let section = section
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("persisted {outer} is not an object"))?;
    match section.get(inner) {
        None => Ok(Vec::new()),
        Some(value) => serde::Deserialize::deserialize(value)
            .map_err(|error| anyhow::anyhow!("malformed persisted {outer}.{inner}: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn finding() -> Value {
        json!({
            "contract": "c",
            "severity": "warning",
            "kind": "shared_element",
            "planes": ["a", "b"],
            "message": "m",
            "element": "s",
            "element_kind": "switch"
        })
    }

    fn metadata(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    fn budgets(used: u64, cap: u64) -> Value {
        json!({
            "hierarchy": {},
            "assessments": [{
                "scope": "net",
                "basis": "configured",
                "members": [{"cell": "net/a", "specification": "s", "count": 1, "power_milliwatts": used}],
                "used_milliwatts": used,
                "effective_cap_milliwatts": cap
            }]
        })
    }

    #[test]
    fn producer_disclosures_read_persisted_findings_and_budgets() {
        let empty = ProducerDisclosures::from_metadata(&Map::new()).unwrap();
        assert!(empty.is_empty());

        let read = ProducerDisclosures::from_metadata(&metadata(json!({
            "isolation_encoding": ISOLATION_FINDINGS_ENCODING,
            "isolation_constraints": {"findings": [finding()]},
            "power_budgets": budgets(2_200, 2_400),
            "constraints": {"contracts": {"c": {}, "b": {}}, "obligations": [
                {"property": "MaxHopCount", "target": "a", "value": 12},
            ]},
        })))
        .unwrap();
        assert_eq!(read.isolation_contracts, ["b", "c"]);
        assert_eq!(read.isolation_findings.len(), 1);
        assert_eq!(read.isolation_findings[0].contract, "c");
        assert_eq!(read.isolation_findings[0].element.as_deref(), Some("s"));
        assert_eq!(read.power_budgets.len(), 1);
        assert_eq!(read.power_budgets[0].percent_of_cap_tenths, 917);
        assert!(read.power_budgets[0].near_cap);

        // Constraints without findings or a token read as empty.
        let quiet = ProducerDisclosures::from_metadata(&metadata(json!({
            "isolation_constraints": {},
        })))
        .unwrap();
        assert!(quiet.is_empty());

        let mut unknown = finding();
        unknown["extra"] = json!(1);
        for (bad, why) in [
            (
                json!({
                    "isolation_encoding": ISOLATION_FINDINGS_ENCODING,
                    "isolation_constraints": {"findings": [unknown]},
                }),
                "unknown field",
            ),
            (
                json!({"isolation_constraints": {"findings": [finding()]}}),
                "isolation_encoding",
            ),
            (
                json!({
                    "isolation_encoding": "computwin.isolation-findings.v0",
                    "isolation_constraints": {"findings": [finding()]},
                }),
                "isolation-findings.v0",
            ),
            (json!({"power_budgets": budgets(2_401, 2_400)}), "over its"),
            (
                json!({"constraints": {"contracts": 1}}),
                "constraints.contracts",
            ),
        ] {
            let error = ProducerDisclosures::from_metadata(&metadata(bad.clone()))
                .expect_err(&bad.to_string());
            assert!(format!("{error:#}").contains(why), "{error:#}");
        }
    }

    #[test]
    fn malformed_disclosure_fields_keep_the_owned_parser_diagnostic() {
        let encoding = json!(ISOLATION_FINDINGS_ENCODING);
        let mut unknown = finding();
        unknown["unattested_member"] = json!(1);
        for malformed in [
            json!("not a findings list"),
            json!([unknown]),
            json!([{"contract": "c", "severity": "invented"}]),
        ] {
            let owned = serde_json::from_value::<Vec<IsolationFinding>>(malformed.clone())
                .unwrap_err()
                .to_string();
            let isolation = json!({"findings": malformed});
            let borrowed =
                ProducerDisclosures::from_fields(Some(&encoding), Some(&isolation), None, None)
                    .unwrap_err()
                    .to_string();
            assert_eq!(
                borrowed,
                format!("malformed persisted isolation_constraints.findings: {owned}")
            );

            let bad_encoding = json!({"format": "v1"});
            let first = ProducerDisclosures::from_fields(
                Some(&bad_encoding),
                Some(&isolation),
                None,
                Some(&Value::Null),
            )
            .unwrap_err()
            .to_string();
            assert_eq!(first, "isolation_encoding is not a string");
        }
    }
}
