//! Explicit constraint domains have identities independent of physical hierarchy.
use crate::constraints::ConstraintOrigin;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Authored network grouping with retained declaration occurrences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "EncodedDomain", into = "EncodedDomain")]
pub struct NetworkDomain {
    pub name: String,
    pub origins: Vec<ConstraintOrigin>,
}
const NETWORK_DOMAIN: &str = "computwin.network-domain.v1";

fn network_domain_identity(domain: &str, name: &str) -> String {
    let bytes = serde_json::to_vec(&(domain, name)).unwrap();
    format!("{:x}", Sha256::digest(bytes))
}

impl NetworkDomain {
    /// Stable semantic identity; source occurrence changes do not rename the domain.
    pub fn id(&self) -> String {
        network_domain_identity(NETWORK_DOMAIN, &self.name)
    }
    /// Validate declaration shape; the enclosing constraint set binds source hashes.
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.name.trim().is_empty(), "empty network domain name");
        anyhow::ensure!(
            !self.origins.is_empty(),
            "network domain lacks declaration origin"
        );
        for origin in &self.origins {
            anyhow::ensure!(
                !origin.file.is_empty() && origin.line != Some(0),
                "invalid network domain declaration origin"
            );
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EncodedDomain {
    id: String,
    name: String,
    origins: Vec<ConstraintOrigin>,
}
impl From<NetworkDomain> for EncodedDomain {
    fn from(value: NetworkDomain) -> Self {
        Self {
            id: value.id(),
            name: value.name,
            origins: value.origins,
        }
    }
}
impl TryFrom<EncodedDomain> for NetworkDomain {
    type Error = anyhow::Error;
    fn try_from(value: EncodedDomain) -> Result<Self, Self::Error> {
        let domain = Self {
            name: value.name,
            origins: value.origins,
        };
        domain.validate()?;
        if value.id != domain.id() {
            anyhow::bail!("network domain identity mismatch");
        }
        Ok(domain)
    }
}

#[cfg(test)]
mod network_domain_identity_tests {
    use super::{network_domain_identity, EncodedDomain, NetworkDomain, NETWORK_DOMAIN};
    use crate::constraints::ConstraintOrigin;

    fn sample() -> NetworkDomain {
        NetworkDomain {
            name: "plane/[0]".into(),
            origins: vec![ConstraintOrigin {
                file: "requirements.tcl".into(),
                line: Some(1),
            }],
        }
    }

    #[test]
    fn the_network_domain_identity_is_the_v1_domain_and_any_other_is_rejected() {
        assert_eq!(NETWORK_DOMAIN, "computwin.network-domain.v1");
        let domain = sample();
        assert_eq!(
            domain.id(),
            network_domain_identity(NETWORK_DOMAIN, &domain.name)
        );
        let decoded = NetworkDomain::try_from(EncodedDomain::from(domain.clone()))
            .expect("v1 network domain identity");
        assert_eq!(decoded, domain);

        for token in [
            "racktwin.network-domain.v1",
            "computwin.network-domain.v2",
            "computwin.network-domain.v0",
            "",
        ] {
            let mut encoded = EncodedDomain::from(domain.clone());
            encoded.id = network_domain_identity(token, &domain.name);
            let error = NetworkDomain::try_from(encoded).expect_err("other identity");
            assert!(
                error
                    .to_string()
                    .contains("network domain identity mismatch"),
                "{token}: {error}"
            );
        }
    }
}
