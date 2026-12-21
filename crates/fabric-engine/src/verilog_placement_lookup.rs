//! Exact authored target and ancestor lookup for placement validation.
use fabric_verilog::{
    elaborate::Instance,
    identity::{HierarchyPath, PathSegment},
};
use std::collections::BTreeMap;

pub(crate) struct PlacementLookup<'a> {
    by_name: BTreeMap<String, &'a Instance>,
    by_path: BTreeMap<&'a [PathSegment], &'a Instance>,
    #[cfg(test)]
    rendered_paths: std::cell::Cell<usize>,
    #[cfg(test)]
    ancestor_probes: std::cell::Cell<usize>,
}

impl<'a> PlacementLookup<'a> {
    pub(crate) fn new(instances: &'a [Instance]) -> anyhow::Result<Self> {
        let mut lookup = Self {
            by_name: BTreeMap::new(),
            by_path: BTreeMap::new(),
            #[cfg(test)]
            rendered_paths: Default::default(),
            #[cfg(test)]
            ancestor_probes: Default::default(),
        };
        for instance in instances {
            let name = lookup.canonical(&instance.path);
            anyhow::ensure!(
                lookup.by_name.insert(name.clone(), instance).is_none(),
                "ambiguous authored hierarchy identity {name}"
            );
            anyhow::ensure!(
                lookup
                    .by_path
                    .insert(instance.path.0.as_slice(), instance)
                    .is_none(),
                "duplicate typed authored hierarchy identity {name}"
            );
        }
        Ok(lookup)
    }

    fn canonical(&self, path: &HierarchyPath) -> String {
        #[cfg(test)]
        self.rendered_paths.set(self.rendered_paths.get() + 1);
        path.canonical()
    }

    pub(crate) fn target(&self, name: &str) -> Option<&'a Instance> {
        self.by_name.get(name).copied()
    }

    pub(crate) fn rack_owner(
        &self,
        target: &HierarchyPath,
        is_rack: impl Fn(&Instance) -> bool,
    ) -> Option<&'a Instance> {
        self.nearest_ancestor(target, is_rack)
    }

    /// The nearest strict ancestor of `target` that satisfies `wanted`.
    pub(crate) fn nearest_ancestor(
        &self,
        target: &HierarchyPath,
        wanted: impl Fn(&Instance) -> bool,
    ) -> Option<&'a Instance> {
        for depth in (1..target.0.len()).rev() {
            #[cfg(test)]
            self.ancestor_probes.set(self.ancestor_probes.get() + 1);
            if let Some(instance) = self.by_path.get(&target.0[..depth]) {
                if wanted(instance) {
                    return Some(*instance);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_verilog::identity::PathSegment;

    fn instance(path: Vec<PathSegment>, kind: &str) -> Instance {
        Instance {
            parent: HierarchyPath(path[..path.len() - 1].to_vec()),
            path: HierarchyPath(path),
            local_name: kind.into(),
            module_type: kind.into(),
            original_module: kind.into(),
            specification: None,
            source: String::new(),
        }
    }
    fn named(name: &str) -> PathSegment {
        PathSegment::Instance { name: name.into() }
    }

    #[test]
    fn ambiguous_display_identity_and_duplicate_typed_identity_reject() {
        let first = instance(vec![named("scope")], "rack");
        let alias = instance(
            vec![PathSegment::Generate {
                name: "scope".into(),
                index: None,
            }],
            "device",
        );
        assert!(PlacementLookup::new(&[first.clone(), alias]).is_err());
        assert!(PlacementLookup::new(&[first.clone(), first]).is_err());
    }

    #[test]
    fn many_placements_bound_path_rendering_and_typed_ancestor_work() {
        let rack = named("literal/rack[0]");
        let mut instances = vec![instance(vec![rack.clone()], "rack")];
        for index in 0..64 {
            instances.push(instance(
                vec![
                    rack.clone(),
                    PathSegment::Generate {
                        name: "nodes".into(),
                        index: Some(index),
                    },
                    named("node"),
                ],
                "device",
            ));
        }
        let lookup = PlacementLookup::new(&instances).unwrap();
        for expected in &instances[1..] {
            assert_eq!(
                lookup.target(&expected.path.canonical()).unwrap().path,
                expected.path
            );
            assert_eq!(
                lookup
                    .rack_owner(&expected.path, |i| i.module_type == "rack")
                    .unwrap()
                    .path,
                instances[0].path
            );
        }
        assert!(
            lookup.target("literal/rack[0]/nodes[0]/node").is_none(),
            "unescaped display text must not alias typed identity"
        );
        assert!(lookup
            .rack_owner(
                &HierarchyPath(vec![named("foreign"), named("node")]),
                |_| true
            )
            .is_none());
        assert!(
            lookup.rendered_paths.get() <= instances.len() + 65,
            "placement targets repeatedly rendered hierarchy paths: {}",
            lookup.rendered_paths.get()
        );
        assert!(
            lookup.ancestor_probes.get() <= 64 * 2 + 1,
            "ancestor lookup scanned unrelated instances: {}",
            lookup.ancestor_probes.get()
        );
    }

    #[test]
    fn nearest_typed_rack_wins_without_prefix_or_generate_aliases() {
        let instances = vec![
            instance(vec![named("r")], "rack"),
            instance(vec![named("r"), named("nested")], "rack"),
            instance(vec![named("r"), named("nested"), named("node")], "device"),
            instance(vec![named("r2"), named("node")], "device"),
            instance(vec![named("r"), named("a[0]")], "device"),
            instance(
                vec![
                    named("r"),
                    PathSegment::Generate {
                        name: "a".into(),
                        index: Some(0),
                    },
                ],
                "device",
            ),
        ];
        let lookup = PlacementLookup::new(&instances).unwrap();
        assert_eq!(
            lookup
                .rack_owner(&instances[2].path, |i| i.module_type == "rack")
                .unwrap()
                .path,
            instances[1].path
        );
        assert!(lookup
            .rack_owner(&instances[3].path, |i| i.module_type == "rack")
            .is_none());
        for expected in &instances[4..] {
            assert_eq!(
                lookup.target(&expected.path.canonical()).unwrap().path,
                expected.path
            );
        }
    }
}
