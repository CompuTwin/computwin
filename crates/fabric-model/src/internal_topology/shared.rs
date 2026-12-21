//! Model-local topology sharing; serialized values remain fully expanded.
use super::{InternalTopologyInstance, TopologyTemplate};
use serde::{
    de::{SeqAccess, Visitor},
    Deserialize, Deserializer, Serialize, Serializer,
};
use std::{
    collections::{hash_map::Entry, HashMap},
    fmt,
    ops::{Deref, DerefMut},
    sync::Arc,
};

/// An exact resolved topology value. Mutable access detaches only this instance.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct SharedTopology(Arc<TopologyTemplate>);

impl From<TopologyTemplate> for SharedTopology {
    fn from(value: TopologyTemplate) -> Self {
        Self(Arc::new(value))
    }
}
impl Deref for SharedTopology {
    type Target = TopologyTemplate;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl DerefMut for SharedTopology {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::make_mut(&mut self.0)
    }
}
impl Serialize for SharedTopology {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for SharedTopology {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        TopologyTemplate::deserialize(deserializer).map(Self::from)
    }
}

/// Full-value hashing only selects candidates; equality decides sharing.
/// Scoped to one producer/decode operation, never a process-global cache.
#[derive(Default)]
pub struct TopologyInterner {
    values: HashMap<SharedTopology, ()>,
}
impl TopologyInterner {
    pub fn intern(&mut self, value: SharedTopology) -> SharedTopology {
        intern_in(&mut self.values, value)
    }
}

fn intern_in<S: std::hash::BuildHasher>(
    values: &mut HashMap<SharedTopology, (), S>,
    value: SharedTopology,
) -> SharedTopology {
    match values.entry(value) {
        Entry::Occupied(entry) => entry.key().clone(),
        Entry::Vacant(entry) => {
            let shared = entry.key().clone();
            entry.insert(());
            shared
        }
    }
}

pub(super) fn deserialize_instances<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<InternalTopologyInstance>, D::Error> {
    struct Instances;
    impl<'de> Visitor<'de> for Instances {
        type Value = Vec<InternalTopologyInstance>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("internal topology instances")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut interner = TopologyInterner::default();
            let mut instances = Vec::new();
            // Intern while decoding, so the entire expanded vector never coexists.
            // Do not validate here: admission owns semantic diagnostic ordering.
            while let Some(mut instance) = seq.next_element::<InternalTopologyInstance>()? {
                instance.topology = interner.intern(instance.topology);
                instances.push(instance);
            }
            Ok(instances)
        }
    }
    deserializer.deserialize_seq(Instances)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasherDefault, Hasher};

    #[derive(Default)]
    struct CollidingHasher;
    impl Hasher for CollidingHasher {
        fn finish(&self) -> u64 {
            0
        }
        fn write(&mut self, _: &[u8]) {}
    }

    #[test]
    fn hash_collisions_do_not_merge_distinct_resolved_values() {
        let mut values = HashMap::with_hasher(BuildHasherDefault::<CollidingHasher>::default());
        let first = SharedTopology::from(TopologyTemplate::default());
        let mut changed = first.clone();
        changed.resources.push(super::super::ServiceResource {
            id: "authored-service".into(),
            capacity_bytes_per_second: Some(96),
        });
        let first = intern_in(&mut values, first);
        let changed = intern_in(&mut values, changed);
        let equal = intern_in(&mut values, TopologyTemplate::default().into());
        assert_eq!(values.len(), 2);
        assert!(Arc::ptr_eq(&first.0, &equal.0));
        assert!(!Arc::ptr_eq(&first.0, &changed.0));
        assert_eq!(changed.resources[0].capacity_bytes_per_second, Some(96));
        assert!(first.resources.is_empty());
    }
}
