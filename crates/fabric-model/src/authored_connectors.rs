//! Design-authored connector catalog entries (RT-ARCH-740, RT-ARCH-799).
//!
//! A design may add connector types to the built-in catalog: a header, a power inlet, a USB
//! plug. An entry is ordinary catalog data (a [`ConnectorSpec`] position classification) plus
//! the facts a mating check needs: which entries it mates with and what each contact carries.
//! The design's catalog is the built-in catalog extended by these entries and admitted once
//! through [`CheckedConnectorCatalog::select_explicit`]; a design with no entries keeps the
//! built-in selection untouched. An entry may not redefine a built-in name differently.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::connector_geometry::{
    default_connector_catalog, ActiveTxRxPair, CheckedConnectorCatalog, ConnectorSpec,
};

/// What a connector carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthoredConnectorKind {
    Optical,
    Electrical,
}

/// The one spelling of the ground contact function. A contact function is free text (`vbus`,
/// `d_minus`), but a ground is a fact the checks use, so it has exactly one identifier and a
/// near miss such as `gnd` is rejected by name (RT-ARCH-740).
pub const GROUND_FUNCTION: &str = "ground";

/// Whether `function` is a spelling of ground other than [`GROUND_FUNCTION`]: `gnd`, `grd`,
/// `Ground`, `ground_` and the like.
fn is_ground_near_miss(function: &str) -> bool {
    if function == GROUND_FUNCTION {
        return false;
    }
    let squeezed: String = function
        .chars()
        .filter(|c| !matches!(c, '_' | '-' | ' ' | '.'))
        .flat_map(char::to_lowercase)
        .collect();
    matches!(squeezed.as_str(), "gnd" | "grd" | "ground" | "grounds")
}

/// What one contact of an authored connector carries, for example `vbus` or `d_minus`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectorContact {
    pub position: u8,
    pub function: String,
}

/// The source of a connector's loss figure: the same three fields as a component's `source`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LossSource {
    pub title: String,
    pub reference: String,
    pub revision: String,
}

/// The largest insertion loss of one mated pair of this connector grade (RT-ARCH-817), whole
/// millidecibels, with the source that states it or the mark that it is configured intent
/// (see [`crate::optical::check_loss_source`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatedPairLoss {
    pub millidecibels: u64,
    pub source: LossSource,
}

/// One design-authored connector catalog entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoredConnector {
    /// The exact spelling a terminal or cable writes in `connector`.
    pub id: String,
    pub kind: AuthoredConnectorKind,
    /// Physical positions or contacts.
    pub positions: u8,
    /// Ordered transmit/receive pairs. Every other position is unused by signaling (a power,
    /// ground or shield contact, or a spare); none is invented from the contact functions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_pairs: Vec<ActiveTxRxPair>,
    /// Other entries, built in or authored, this one mates with. Mating is symmetric.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mates_with: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contacts: Vec<ConnectorContact>,
    /// The insertion loss of one mated pair (RT-ARCH-817); optical entries only. A grade is an
    /// entry (for example a low-loss MPO12 that mates `Mpo12`); a built-in name may be repeated
    /// to state its loss for this design. Absent means the loss is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mated_pair_loss: Option<MatedPairLoss>,
}

/// An authored catalog entry or the catalog it extends is wrong. `entry` names the entry when
/// one is at fault, so a reader can name the file that defined it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{}{message}", entry.as_ref().map(|e| format!("connector `{e}`: ")).unwrap_or_default())]
pub struct AuthoredCatalogError {
    pub entry: Option<String>,
    pub message: String,
}

impl AuthoredCatalogError {
    fn entry(entry: &str, message: impl Into<String>) -> Self {
        Self {
            entry: Some(entry.to_owned()),
            message: message.into(),
        }
    }
}

impl AuthoredConnector {
    /// The position classification this entry contributes to the catalog.
    pub fn profile(&self) -> ConnectorSpec {
        let paired: BTreeSet<u8> = self
            .active_pairs
            .iter()
            .flat_map(|pair| [pair.tx_position, pair.rx_position])
            .collect();
        ConnectorSpec {
            position_count: self.positions,
            active_pairs: self.active_pairs.clone(),
            unused_positions: (0..self.positions)
                .filter(|position| !paired.contains(position))
                .collect(),
        }
    }

    /// Whether the entry is well formed on its own, before any other entry is known.
    pub fn check(&self) -> Result<(), AuthoredCatalogError> {
        let fail = |message: String| Err(AuthoredCatalogError::entry(&self.id, message));
        if self.id.trim().is_empty() || self.id.trim() != self.id {
            return fail("id must be a nonempty name without surrounding whitespace".into());
        }
        self.profile()
            .check()
            .map_err(|defect| AuthoredCatalogError::entry(&self.id, defect.to_string()))?;
        let mut seen = BTreeSet::new();
        for contact in &self.contacts {
            if contact.position >= self.positions {
                return fail(format!(
                    "contact position {} is outside the {} positions",
                    contact.position, self.positions
                ));
            }
            if !seen.insert(contact.position) {
                return fail(format!(
                    "contact position {} is described more than once",
                    contact.position
                ));
            }
            if contact.function.trim().is_empty() {
                return fail(format!(
                    "contact {} has an empty function",
                    contact.position
                ));
            }
            if is_ground_near_miss(&contact.function) {
                return fail(format!(
                    "contact {} is written `{}`; the ground function is spelled `{GROUND_FUNCTION}`",
                    contact.position, contact.function
                ));
            }
        }
        // A contact that carries a signal is not the ground (lane j is active pair j).
        for contact in self
            .contacts
            .iter()
            .filter(|c| c.function == GROUND_FUNCTION)
        {
            if let Some(lane) = self.active_pairs.iter().position(|pair| {
                pair.tx_position == contact.position || pair.rx_position == contact.position
            }) {
                return fail(format!(
                    "contact {} is a ground but active pair {lane} uses it",
                    contact.position
                ));
            }
        }
        if let Some(loss) = &self.mated_pair_loss {
            if self.kind != AuthoredConnectorKind::Optical {
                return fail("mated_pair_loss belongs to an optical connector".into());
            }
            crate::optical::check_loss_source(
                &loss.source.title,
                &loss.source.reference,
                &loss.source.revision,
            )
            .map_err(|message| AuthoredCatalogError::entry(&self.id, message))?;
        }
        let mut mates = BTreeSet::new();
        for mate in &self.mates_with {
            if mate.is_empty() || !mates.insert(mate) {
                return fail(format!(
                    "mates_with names `{mate}`, which is empty or listed twice"
                ));
            }
        }
        Ok(())
    }
}

/// The design's checked catalog: the built-in catalog extended by `authored`.
///
/// With no entries this is exactly the built-in selection. Otherwise it is an explicit catalog
/// of the built-in profiles plus the authored ones. An entry that repeats a built-in name must
/// describe the same profile and add nothing else; any other use of a built-in name is an
/// error, as is a name that differs from another only in case (the producer resolves
/// spellings strictly). Every `mates_with` must name a catalog entry with equal positions.
pub fn design_connector_catalog(
    authored: &[AuthoredConnector],
) -> Result<CheckedConnectorCatalog, AuthoredCatalogError> {
    let builtin = default_connector_catalog();
    if authored.is_empty() {
        return CheckedConnectorCatalog::select_builtin().map_err(|error| AuthoredCatalogError {
            entry: None,
            message: error.to_string(),
        });
    }
    let mut profiles = builtin.clone();
    let mut by_id: BTreeMap<&str, &AuthoredConnector> = BTreeMap::new();
    for entry in authored {
        entry.check()?;
        if by_id.insert(entry.id.as_str(), entry).is_some() {
            return Err(AuthoredCatalogError::entry(
                &entry.id,
                "is defined more than once",
            ));
        }
        if let Some(existing) = builtin.get(&entry.id) {
            // Repeating a built-in name adds nothing but the loss of its mated pair.
            if existing != &entry.profile()
                || !entry.mates_with.is_empty()
                || !entry.contacts.is_empty()
            {
                return Err(AuthoredCatalogError::entry(
                    &entry.id,
                    "redefines a built-in connector differently; choose another name",
                ));
            }
            continue;
        }
        if let Some(other) = profiles
            .keys()
            .find(|key| key.eq_ignore_ascii_case(&entry.id))
        {
            return Err(AuthoredCatalogError::entry(
                &entry.id,
                format!("differs from `{other}` only in case; spellings resolve exactly"),
            ));
        }
        profiles.insert(entry.id.clone(), entry.profile());
    }
    for entry in authored {
        for mate in &entry.mates_with {
            let Some(profile) = profiles.get(mate) else {
                return Err(AuthoredCatalogError::entry(
                    &entry.id,
                    format!(
                        "mates_with `{mate}`, which is neither a built-in connector nor defined \
                         in this design's connector catalog"
                    ),
                ));
            };
            if profile.position_count != entry.positions {
                return Err(AuthoredCatalogError::entry(
                    &entry.id,
                    format!(
                        "has {} positions but mates_with `{mate}`, which has {}",
                        entry.positions, profile.position_count
                    ),
                ));
            }
            if let Some(other) = by_id.get(mate.as_str()) {
                check_grounds_mate(entry, other)?;
            }
        }
    }
    CheckedConnectorCatalog::select_extended(profiles, authored.to_vec()).map_err(|error| {
        AuthoredCatalogError {
            entry: None,
            message: error.to_string(),
        }
    })
}

/// A ground contact mates a ground contact: where both mates describe their contacts and one
/// position is the ground, the other is too.
fn check_grounds_mate(
    lister: &AuthoredConnector,
    mate: &AuthoredConnector,
) -> Result<(), AuthoredCatalogError> {
    if lister.contacts.is_empty() || mate.contacts.is_empty() {
        return Ok(());
    }
    fn function(entry: &AuthoredConnector, position: u8) -> Option<&str> {
        entry
            .contacts
            .iter()
            .find(|c| c.position == position)
            .map(|c| c.function.as_str())
    }
    for position in 0..lister.positions {
        let (one, other) = (function(lister, position), function(mate, position));
        let is_ground = |f: Option<&str>| f == Some(GROUND_FUNCTION);
        // A position one side leaves undescribed is the mating check's finding, not this one's.
        if is_ground(one) == is_ground(other) || one.is_none() || other.is_none() {
            continue;
        }
        let (grounded, plain, found) = if is_ground(one) {
            (lister, mate, other)
        } else {
            (mate, lister, one)
        };
        return Err(AuthoredCatalogError::entry(
            &lister.id,
            format!(
                "ground contact {position} of {} mates {} contact {position}, which is {}, not ground",
                grounded.id,
                plain.id,
                found.unwrap_or_default()
            ),
        ));
    }
    Ok(())
}

/// How two connector spellings meet: the one answer every place two connectors meet gives
/// (a cable end on a face, an internal link or board trace end on a terminal).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mating {
    /// They mate.
    Mates,
    /// They are unlike and neither lists the other as a mate.
    NoMate,
    /// They list each other as mates but their contacts do not agree, worded for the failure.
    Contacts(String),
}

/// Whether a connector spelling mates its own spelling (RT-ARCH-974): an authored entry that
/// lists `mates_with` states its whole mating set, so it mates itself only if it lists itself (a
/// plug does not mate a plug, a C13 connector does not mate a C13 connector); an entry that lists
/// no mates, and a built-in connector (LC, MPO), mates its equal spelling.
pub fn mates_itself(authored: &[AuthoredConnector], id: &str) -> bool {
    authored
        .iter()
        .find(|entry| entry.id == id)
        .map_or(true, |entry| {
            entry.mates_with.is_empty() || entry.mates_with.iter().any(|mate| mate == id)
        })
}

/// How two connector spellings meet. Equal spellings mate when the spelling mates itself (a
/// fiber LC to its LC, see [`mates_itself`]), and an authored entry mates the entries it lists, in
/// either direction, provided the contacts the two describe agree (see [`contact_disagreement`]).
pub fn mating(authored: &[AuthoredConnector], a: &str, b: &str) -> Mating {
    if a == b {
        return if mates_itself(authored, a) {
            Mating::Mates
        } else {
            Mating::NoMate
        };
    }
    match contact_disagreement(authored, a, b) {
        Some(why) => Mating::Contacts(why),
        None if lists_as_mates(authored, a, b) => Mating::Mates,
        None => Mating::NoMate,
    }
}

/// Whether two connector spellings mate (see [`mating`]).
pub fn connectors_mate(authored: &[AuthoredConnector], a: &str, b: &str) -> bool {
    mating(authored, a, b) == Mating::Mates
}

/// Whether either entry lists the other as a mate.
fn lists_as_mates(authored: &[AuthoredConnector], a: &str, b: &str) -> bool {
    authored.iter().any(|entry| {
        (entry.id == a && entry.mates_with.iter().any(|mate| mate == b))
            || (entry.id == b && entry.mates_with.iter().any(|mate| mate == a))
    })
}

/// Why two entries that list each other as mates cannot mate on their contacts, worded for the
/// mating failure: the first contact on which they disagree (the function each carries, or that
/// one side does not describe the contact), or, when only one of them describes its contacts,
/// that they cannot be compared. `None` for a pair that does not list each other as mates (it
/// fails as unlike connectors, with no contact named), when neither entry describes contacts
/// (there is nothing to compare) or when all agree.
pub fn contact_disagreement(authored: &[AuthoredConnector], a: &str, b: &str) -> Option<String> {
    if a == b || !lists_as_mates(authored, a, b) {
        return None;
    }
    let find = |id: &str| authored.iter().find(|entry| entry.id == id);
    let (first, second) = (find(a), find(b));
    let described =
        |entry: Option<&AuthoredConnector>| entry.is_some_and(|e| !e.contacts.is_empty());
    match (described(first), described(second)) {
        (false, false) => return None,
        (true, false) => {
            return Some(format!(
                "contact table missing: {a} describes its contacts but {b} describes none, so they cannot be compared"
            ))
        }
        (false, true) => {
            return Some(format!(
                "contact table missing: {b} describes its contacts but {a} describes none, so they cannot be compared"
            ))
        }
        (true, true) => {}
    }
    let (first, second) = (first?, second?);
    fn function(entry: &AuthoredConnector, position: u8) -> Option<&str> {
        entry
            .contacts
            .iter()
            .find(|contact| contact.position == position)
            .map(|contact| contact.function.as_str())
    }
    let describe = |function: Option<&str>| function.unwrap_or("undescribed").to_owned();
    (0..first.positions.max(second.positions)).find_map(|position| {
        let (one, other) = (function(first, position), function(second, position));
        (one != other).then(|| {
            format!(
                "contact {position} is {} on {a} but {} on {b}",
                describe(one),
                describe(other)
            )
        })
    })
}

/// Whether `connector` is electrical: a sourced built-in cage or an authored electrical entry.
pub fn is_electrical_connector(authored: &[AuthoredConnector], connector: &str) -> bool {
    crate::electrical_contacts::electrical_connector(connector).is_ok()
        || authored
            .iter()
            .any(|entry| entry.id == connector && entry.kind == AuthoredConnectorKind::Electrical)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, positions: u8) -> AuthoredConnector {
        AuthoredConnector {
            id: id.into(),
            kind: AuthoredConnectorKind::Electrical,
            positions,
            active_pairs: vec![],
            mates_with: vec![],
            contacts: vec![],
            mated_pair_loss: None,
        }
    }

    #[test]
    fn no_entries_keep_the_builtin_selection() {
        let catalog = design_connector_catalog(&[]).unwrap();
        assert_eq!(
            catalog.selection(),
            crate::connector_geometry::ConnectorCatalogSelection::BuiltIn
        );
        assert_eq!(catalog.profiles(), &default_connector_catalog());
    }

    #[test]
    fn entries_extend_the_builtin_catalog() {
        let mut plug = entry("Plug", 4);
        plug.mates_with = vec!["Receptacle".into()];
        let catalog = design_connector_catalog(&[plug, entry("Receptacle", 4)]).unwrap();
        assert_eq!(catalog.get("Plug").unwrap().position_count, 4);
        assert!(catalog.get("LcDuplex").is_some());
        assert_eq!(
            catalog.get("Plug").unwrap().unused_positions,
            vec![0, 1, 2, 3]
        );
    }

    #[test]
    fn redefining_a_builtin_differently_is_rejected_and_repeating_it_is_not() {
        let error = design_connector_catalog(&[entry("LcDuplex", 4)]).unwrap_err();
        assert_eq!(error.entry.as_deref(), Some("LcDuplex"));
        assert!(
            error.message.contains("redefines a built-in connector"),
            "{error}"
        );
        let builtin = default_connector_catalog()["LcDuplex"].clone();
        let same = AuthoredConnector {
            active_pairs: builtin.active_pairs.clone(),
            ..entry("LcDuplex", builtin.position_count)
        };
        assert!(design_connector_catalog(&[same]).is_ok());
    }

    fn loss(millidecibels: u64, title: &str, reference: &str, revision: &str) -> MatedPairLoss {
        MatedPairLoss {
            millidecibels,
            source: LossSource {
                title: title.into(),
                reference: reference.into(),
                revision: revision.into(),
            },
        }
    }

    #[test]
    fn a_built_in_name_may_be_repeated_to_state_its_pair_loss() {
        let builtin = default_connector_catalog()["Mpo12"].clone();
        let stated = AuthoredConnector {
            kind: AuthoredConnectorKind::Optical,
            active_pairs: builtin.active_pairs.clone(),
            mated_pair_loss: Some(loss(500, "Configured fixture", "ticket", "1")),
            ..entry("Mpo12", builtin.position_count)
        };
        let catalog = design_connector_catalog(&[stated.clone()]).unwrap();
        assert_eq!(catalog.profiles()["Mpo12"], builtin);
        // Repeating it differently is still refused.
        let other = AuthoredConnector {
            positions: 8,
            ..stated
        };
        assert!(design_connector_catalog(&[other]).is_err());
    }

    #[test]
    fn a_grade_is_its_own_entry_that_mates_its_base_connector() {
        let builtin = default_connector_catalog()["Mpo12"].clone();
        let grade = AuthoredConnector {
            kind: AuthoredConnectorKind::Optical,
            active_pairs: builtin.active_pairs.clone(),
            mates_with: vec!["Mpo12".into()],
            mated_pair_loss: Some(loss(
                250,
                "Vendor connector datasheet",
                "https://example.com/mpo-elite.pdf",
                "revision B, retrieved 2026-11-16",
            )),
            ..entry("Mpo12LowLoss", builtin.position_count)
        };
        let catalog = design_connector_catalog(&[grade.clone()]).unwrap();
        assert!(connectors_mate(catalog.authored(), "Mpo12LowLoss", "Mpo12"));
        assert_eq!(
            catalog.authored()[0]
                .mated_pair_loss
                .as_ref()
                .unwrap()
                .millidecibels,
            250
        );
    }

    #[test]
    fn a_pair_loss_needs_an_optical_entry_and_a_source() {
        let builtin = default_connector_catalog()["LcDuplex"].clone();
        let optical = AuthoredConnector {
            kind: AuthoredConnectorKind::Optical,
            active_pairs: builtin.active_pairs.clone(),
            ..entry("LcDuplex", builtin.position_count)
        };
        let electrical = AuthoredConnector {
            kind: AuthoredConnectorKind::Electrical,
            mated_pair_loss: Some(loss(100, "Configured", "x", "1")),
            ..optical.clone()
        };
        assert!(electrical.check().is_err());
        for bad in [
            loss(100, "Vendor datasheet", "https://example.com", "rev B"),
            loss(
                100,
                "Vendor datasheet",
                "datasheet.pdf",
                "retrieved 2026-11-16",
            ),
            loss(100, "", "x", "1"),
        ] {
            let entry = AuthoredConnector {
                mated_pair_loss: Some(bad),
                ..optical.clone()
            };
            assert!(entry.check().is_err());
        }
        // Zero is a stated value, not an absent one.
        let zero = AuthoredConnector {
            mated_pair_loss: Some(loss(0, "Configured", "x", "1")),
            ..optical
        };
        assert!(zero.check().is_ok());
    }

    #[test]
    fn dangling_and_mismatched_mates_name_the_entry() {
        let mut plug = entry("Plug", 4);
        plug.mates_with = vec!["Nowhere".into()];
        let error = design_connector_catalog(&[plug.clone()]).unwrap_err();
        assert!(
            error
                .to_string()
                .starts_with("connector `Plug`: mates_with `Nowhere`"),
            "{error}"
        );
        plug.mates_with = vec!["Receptacle".into()];
        let error = design_connector_catalog(&[plug, entry("Receptacle", 3)]).unwrap_err();
        assert!(error.message.contains("has 4 positions"), "{error}");
    }

    #[test]
    fn mates_that_disagree_on_a_contact_do_not_mate() {
        let contact = |position: u8, function: &str| ConnectorContact {
            position,
            function: function.into(),
        };
        let mut plug = entry("Plug", 2);
        plug.mates_with = vec!["Receptacle".into()];
        plug.contacts = vec![contact(0, "a"), contact(1, "b")];
        let mut receptacle = entry("Receptacle", 2);
        receptacle.mates_with = vec!["Plug".into()];
        receptacle.contacts = vec![contact(0, "a"), contact(1, "c")];
        let authored = [plug, receptacle];
        assert!(!connectors_mate(&authored, "Plug", "Receptacle"));
        assert!(!connectors_mate(&authored, "Receptacle", "Plug"));
        assert_eq!(
            contact_disagreement(&authored, "Plug", "Receptacle").unwrap(),
            "contact 1 is b on Plug but c on Receptacle"
        );
    }

    fn contact(position: u8, function: &str) -> ConnectorContact {
        ConnectorContact {
            position,
            function: function.into(),
        }
    }

    /// A contact note is part of a mating refusal only for a pair that lists each other as
    /// mates; two entries that do not mate fail as unlike connectors, with no contact named.
    #[test]
    fn a_contact_note_is_given_only_for_a_listed_pair() {
        let mut plug = entry("Plug", 2);
        plug.contacts = vec![contact(0, "a"), contact(1, "b")];
        let mut other = entry("Other", 2);
        other.contacts = vec![contact(0, "a"), contact(1, "c")];
        let authored = [plug, other];
        assert!(!connectors_mate(&authored, "Plug", "Other"));
        assert_eq!(contact_disagreement(&authored, "Plug", "Other"), None);
        assert_eq!(mating(&authored, "Plug", "Other"), Mating::NoMate);
    }

    /// A listed pair of which only one entry describes its contacts cannot be compared; it does
    /// not mate, and the refusal says why (RT-ARCH-799).
    #[test]
    fn a_listed_pair_with_one_contact_table_does_not_mate_and_says_so() {
        let mut plug = entry("Plug", 2);
        plug.mates_with = vec!["Receptacle".into()];
        plug.contacts = vec![contact(0, "a"), contact(1, "b")];
        let authored = [plug, entry("Receptacle", 2)];
        for (a, b) in [("Plug", "Receptacle"), ("Receptacle", "Plug")] {
            assert!(!connectors_mate(&authored, a, b));
            let Mating::Contacts(why) = mating(&authored, a, b) else {
                panic!("{a} and {b} must be refused for their contacts");
            };
            assert!(
                why.contains("Plug describes its contacts but Receptacle describes none"),
                "{why}"
            );
        }
    }

    #[test]
    fn mating_is_symmetric_and_includes_equal_spellings() {
        let mut plug = entry("Plug", 4);
        plug.mates_with = vec!["Receptacle".into()];
        let authored = [plug, entry("Receptacle", 4)];
        assert!(connectors_mate(&authored, "Plug", "Receptacle"));
        assert!(connectors_mate(&authored, "Receptacle", "Plug"));
        assert!(connectors_mate(&authored, "LcDuplex", "LcDuplex"));
        assert!(!connectors_mate(&authored, "Plug", "Plug2"));
        assert!(!connectors_mate(&authored, "LcDuplex", "Mpo12"));
    }
}
