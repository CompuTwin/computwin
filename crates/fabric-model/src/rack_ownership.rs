//! Typed rack identity registry and persisted rack ownership.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;

use crate::rack_identity::{RackElevationAbsenceReason, RackIdentity, RackIdentityError};

/// One allocator for every rack identity of a resolution namespace.
#[derive(Debug, Default, Clone)]
pub struct RackIdentityRegistry {
    identities: BTreeSet<RackIdentity>,
    keys: BTreeMap<String, RackIdentity>,
}

impl RackIdentityRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Allocate `identity` before any untyped map insertion keyed by its
    /// compatibility key. Returns that key on success.
    pub fn allocate(&mut self, identity: RackIdentity) -> Result<String, RackIdentityError> {
        if self.identities.contains(&identity) {
            return Err(RackIdentityError::DuplicateIdentity(identity));
        }
        let key = identity.compatibility_key();
        if let Some(existing) = self.keys.get(&key) {
            return Err(RackIdentityError::CompatibilityKeyCollision {
                key,
                existing: existing.clone(),
                incoming: identity,
            });
        }
        self.keys.insert(key.clone(), identity.clone());
        self.identities.insert(identity);
        Ok(key)
    }

    /// Typed owner of a compatibility key allocated by this registry.
    pub fn owner_of_key(&self, key: &str) -> Option<&RackIdentity> {
        self.keys.get(key)
    }

    pub fn contains(&self, identity: &RackIdentity) -> bool {
        self.identities.contains(identity)
    }

    pub fn len(&self) -> usize {
        self.identities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.identities.is_empty()
    }

    /// Allocated identities in canonical typed order.
    pub fn identities(&self) -> impl Iterator<Item = &RackIdentity> {
        self.identities.iter()
    }
}

/// A rack-keyed map whose every entry has an allocated typed owner.
///
/// Reads go through [`Deref`] to the compatibility-keyed map. Writes exist only
/// as [`RackNamespace::insert`], which allocates first, so no producer can
/// overwrite or alias another producer through string equality.
#[derive(Debug, Clone)]
pub struct RackNamespace<T> {
    registry: RackIdentityRegistry,
    entries: BTreeMap<String, T>,
}

impl<T> Default for RackNamespace<T> {
    fn default() -> Self {
        Self {
            registry: RackIdentityRegistry::new(),
            entries: BTreeMap::new(),
        }
    }
}

impl<T> Deref for RackNamespace<T> {
    type Target = BTreeMap<String, T>;

    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

impl<T> RackNamespace<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Seed a namespace with authored entries. Each key is owned by its
    /// authored symbolic identity, never by a generated role.
    pub fn authored(entries: BTreeMap<String, T>) -> Self {
        let mut namespace = Self::new();
        for (id, value) in entries {
            namespace
                .insert(RackIdentity::authored(id), value)
                .expect("distinct authored map keys are distinct authored identities");
        }
        namespace
    }

    /// Allocate `identity` and insert `value` under its compatibility key.
    pub fn insert(
        &mut self,
        identity: RackIdentity,
        value: T,
    ) -> Result<String, RackIdentityError> {
        let key = self.registry.allocate(identity)?;
        self.entries.insert(key.clone(), value);
        Ok(key)
    }

    /// Value owned by exactly this typed identity.
    pub fn get_owned(&self, identity: &RackIdentity) -> Option<&T> {
        let key = identity.compatibility_key();
        (self.registry.owner_of_key(&key) == Some(identity))
            .then(|| self.entries.get(&key))
            .flatten()
    }

    pub fn contains_identity(&self, identity: &RackIdentity) -> bool {
        self.registry.contains(identity)
    }

    /// Typed owner of one compatibility key.
    pub fn owner_of_key(&self, key: &str) -> Option<&RackIdentity> {
        self.registry.owner_of_key(key)
    }

    /// The authored entry that the DSL's declared reserved-key rule binds to
    /// `generated`: an authored elevation whose ID equals the generated rack's
    /// compatibility spelling (`compute_rack`, `<tier>_rack`). The binding is
    /// recorded by the caller as typed ownership; it is never an overwrite.
    pub fn authored_binding_for(&self, generated: &RackIdentity) -> Option<&str> {
        let key = generated.compatibility_key();
        match self.registry.owner_of_key(&key) {
            Some(RackIdentity::Authored { id }) if *id == key => Some(id.as_str()),
            _ => None,
        }
    }

    /// Compatibility key → typed owner for every entry.
    pub fn owners(&self) -> BTreeMap<String, RackIdentity> {
        self.entries
            .keys()
            .map(|key| {
                let owner = self
                    .registry
                    .owner_of_key(key)
                    .expect("every namespace entry was allocated")
                    .clone();
                (key.clone(), owner)
            })
            .collect()
    }

    /// Split at the structural boundary into the untyped compatibility map and
    /// its typed owners.
    pub fn into_parts(self) -> (BTreeMap<String, T>, BTreeMap<String, RackIdentity>) {
        let owners = self.owners();
        (self.entries, owners)
    }
}

/// Typed ownership of every rack template and rack elevation emitted by one
/// intent resolution. Keys are the compatibility spellings used by the
/// structural maps; values are their typed owners.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RackOwnership {
    pub templates: BTreeMap<String, RackIdentity>,
    pub elevations: BTreeMap<String, RackIdentity>,
    /// Template key → elevation key for every generated template that claims
    /// an exact physical elevation.
    pub elevation_bindings: BTreeMap<String, String>,
    /// Template key → typed reason for every generated template that has no
    /// exact elevation (RT-ARCH-088). Its children are typed-unplaced.
    pub elevation_absences: BTreeMap<String, RackElevationAbsenceReason>,
}

impl RackOwnership {
    /// The persisted form ([`crate::rack_identity::RACK_OWNERSHIP_FORMAT`]).
    pub fn encode(&self) -> crate::rack_identity::PersistedRackOwnership {
        let rows = |map: &BTreeMap<String, RackIdentity>| {
            map.iter()
                .map(|(key, identity)| (key.clone(), identity.encode_v1()))
                .collect()
        };
        crate::rack_identity::PersistedRackOwnership {
            format: crate::rack_identity::RACK_OWNERSHIP_FORMAT.to_string(),
            templates: rows(&self.templates),
            elevations: rows(&self.elevations),
            elevation_bindings: self.elevation_bindings.clone(),
            elevation_absences: self.elevation_absences.clone(),
        }
    }

    /// Decode a persisted form. Any format other than
    /// [`crate::rack_identity::RACK_OWNERSHIP_FORMAT`] is rejected. Every identity
    /// is decoded from its versioned encoding and must re-derive exactly its
    /// row key; keys are never parsed. Every binding must name an owned
    /// template and an owned elevation. Every absence must name an owned
    /// template that claims no elevation.
    pub fn decode(
        rows: &crate::rack_identity::PersistedRackOwnership,
    ) -> Result<Self, RackIdentityError> {
        crate::format_id::admit_format(
            "rack ownership",
            &rows.format,
            crate::rack_identity::RACK_OWNERSHIP_FORMAT,
        )
        .map_err(RackIdentityError::InvalidPersistedOwnership)?;
        let decode = |rows: &BTreeMap<String, String>| {
            let mut map = BTreeMap::new();
            let mut registry = RackIdentityRegistry::new();
            for (key, encoded) in rows {
                let identity = RackIdentity::decode_v1(encoded)?;
                let derived = registry.allocate(identity.clone())?;
                if derived != *key {
                    return Err(RackIdentityError::InvalidPersistedOwnership(format!(
                        "row key '{key}' differs from its typed owner's key '{derived}'"
                    )));
                }
                map.insert(key.clone(), identity);
            }
            Ok(map)
        };
        let ownership = Self {
            templates: decode(&rows.templates)?,
            elevations: decode(&rows.elevations)?,
            elevation_bindings: rows.elevation_bindings.clone(),
            elevation_absences: rows.elevation_absences.clone(),
        };
        for (template, elevation) in &ownership.elevation_bindings {
            if !ownership.templates.contains_key(template)
                || !ownership.elevations.contains_key(elevation)
            {
                return Err(RackIdentityError::InvalidPersistedOwnership(format!(
                    "elevation binding '{template}' -> '{elevation}' names an unowned rack"
                )));
            }
        }
        for (template, reason) in &ownership.elevation_absences {
            if !ownership.templates.contains_key(template) {
                return Err(RackIdentityError::InvalidPersistedOwnership(format!(
                    "elevation absence '{template}' ({reason}) names an unowned template"
                )));
            }
            if ownership.elevation_bindings.contains_key(template) {
                return Err(RackIdentityError::InvalidPersistedOwnership(format!(
                    "template '{template}' both claims an elevation and records {reason}"
                )));
            }
        }
        Ok(ownership)
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;
    use crate::rack_identity::{PersistedRackOwnership, RACK_OWNERSHIP_FORMAT};

    #[test]
    fn the_rack_ownership_format_is_v1_and_any_other_is_rejected() {
        assert_eq!(RACK_OWNERSHIP_FORMAT, "computwin.rack-ownership/v1");
        let encoded = RackOwnership::default().encode();
        assert_eq!(encoded.format, RACK_OWNERSHIP_FORMAT);
        assert_eq!(
            RackOwnership::decode(&encoded).unwrap(),
            RackOwnership::default()
        );
        for other in [
            "computwin.rack-ownership/v2",
            "computwin.rack-ownership/v0",
            "racktwin.rack-ownership/v1",
            "",
        ] {
            let rows = PersistedRackOwnership {
                format: other.into(),
                ..encoded.clone()
            };
            assert_eq!(
                RackOwnership::decode(&rows).unwrap_err().to_string(),
                format!(
                    "invalid persisted rack ownership: unsupported rack ownership format: found \
                     {other}, accepted computwin.rack-ownership/v1"
                )
            );
        }
    }
}
