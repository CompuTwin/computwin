//! The one rule for format identifiers (RT-ARCH-810).
//!
//! Every format, digest and contract identifier is fixed at `v1` and has exactly one accepted
//! version. A schema change edits the format in place and updates every in-repo user in the same
//! commit; nothing here, or anywhere, selects between versions or reads an older one. Any
//! other version is rejected with the one message built by [`unsupported_format`].

/// Typed artifact declaration shared with CLI authority markers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SystemModelFormat {
    #[serde(rename = "computwin.physical-snapshot.v1")]
    Physical,
}

impl SystemModelFormat {
    /// Whether the archive uses the normalized relational physical snapshot layout.
    pub const fn is_physical(self) -> bool {
        matches!(self, Self::Physical)
    }

    /// Whether the archive is a sealed normalized SQLite database (`model.sqlite`).
    pub const fn is_normalized_sqlite(self) -> bool {
        matches!(self, Self::Physical)
    }
}

/// The message every reader gives for a format it does not accept: it names what was read,
/// the version found and the version accepted.
///
/// `what` is the kind of thing read (`manifest`, `system model`, `FabricDef`, ...); `found` and
/// `accepted` are the format identifiers (or version numbers) as written.
pub fn unsupported_format(what: &str, found: &str, accepted: &str) -> String {
    format!("unsupported {what} format: found {found}, accepted {accepted}")
}

/// Accept only `accepted`; any other `found` is rejected with [`unsupported_format`].
pub fn admit_format(what: &str, found: &str, accepted: &str) -> Result<(), String> {
    if found == accepted {
        Ok(())
    } else {
        Err(unsupported_format(what, found, accepted))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_accepted_format_is_read_and_any_other_is_rejected_with_the_common_message() {
        assert_eq!(
            admit_format("manifest", "computwin.design.v1", "computwin.design.v1"),
            Ok(())
        );
        for found in [
            "computwin.design.v2",
            "computwin.design.v0",
            "racktwin.design.v1",
            "",
        ] {
            assert_eq!(
                admit_format("manifest", found, "computwin.design.v1"),
                Err(format!(
                    "unsupported manifest format: found {found}, accepted computwin.design.v1"
                ))
            );
        }
    }
}
