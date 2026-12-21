//! Assemble an owner's topology once per exact ordered set of typed rows.
use super::{component_forwards, is_switch_chip, ComponentLookup};
use fabric_model::{
    internal_graph::{component_path, ROOT_ID},
    internal_topology as native,
};
use fabric_verilog::identity::escape;
use std::{
    collections::{hash_map::DefaultHasher, BTreeMap, HashMap},
    hash::{Hash, Hasher},
    sync::Arc,
};

#[derive(Default)]
struct Components {
    rows: Vec<Arc<native::TopologyComponent>>,
    by_value: HashMap<Arc<native::TopologyComponent>, usize>,
}

impl Components {
    fn intern(&mut self, row: native::TopologyComponent) -> usize {
        if let Some(&id) = self.by_value.get(&row) {
            return id;
        }
        let id = self.rows.len();
        let row = Arc::new(row);
        self.by_value.insert(Arc::clone(&row), id);
        self.rows.push(row);
        id
    }

    fn get(&self, id: usize) -> &native::TopologyComponent {
        &self.rows[id]
    }
}

/// Complete row input after ownership and the actual placed mates are checked.
/// Component names are relative to the owner and borrow validated paths.
#[derive(Clone, Copy, Hash)]
pub(super) struct Link<'a> {
    pub(super) relation: &'static str,
    pub(super) from: (&'a str, &'a str),
    pub(super) to: (&'a str, &'a str),
    pub(super) medium: &'a str,
    pub(super) bidirectional: bool,
}

impl Link<'_> {
    fn render(self) -> native::TopologyLink {
        let port = escape(self.from.1);
        let id = if self.from.0 == ROOT_ID {
            format!("{}/{port}", self.relation)
        } else {
            format!("{}/{}/{port}", self.from.0, self.relation)
        };
        let endpoint = |(component, terminal): (&str, &str)| native::TopologyEndpoint {
            component: component.to_owned(),
            port: Some(terminal.to_owned()),
        };
        native::TopologyLink {
            id,
            from: endpoint(self.from),
            to: endpoint(self.to),
            medium: self.medium.to_owned(),
            bidirectional: self.bidirectional,
            resources: vec![],
        }
    }

    fn matches(self, relation: &str, row: &native::TopologyLink) -> bool {
        self.relation == relation
            && self.from.0 == row.from.component
            && Some(self.from.1) == row.from.port.as_deref()
            && self.to.0 == row.to.component
            && Some(self.to.1) == row.to.port.as_deref()
            && self.medium == row.medium
            && self.bidirectional == row.bidirectional
    }
}

#[derive(Default)]
struct Links {
    rows: Vec<(&'static str, native::TopologyLink)>,
    by_key: HashMap<u64, Vec<usize>>,
    rendered: usize,
}

impl Links {
    fn intern(&mut self, link: Link<'_>) -> usize {
        let mut hash = DefaultHasher::new();
        link.hash(&mut hash);
        let key = hash.finish();
        if let Some(&id) = self.by_key.get(&key).into_iter().flatten().find(|&&id| {
            let (relation, row) = &self.rows[id];
            link.matches(relation, row)
        }) {
            return id;
        }
        let id = self.rows.len();
        let row = self.render(link);
        self.rows.push((link.relation, row));
        self.by_key.entry(key).or_default().push(id);
        id
    }

    fn render(&mut self, link: Link<'_>) -> native::TopologyLink {
        {
            self.rendered += 1;
        }
        link.render()
    }
}

#[derive(Default, Hash, PartialEq, Eq)]
struct References {
    components: Vec<usize>,
    links: Vec<usize>,
}

#[derive(Hash)]
struct Assembly {
    references: Option<References>,
    // Additional rows can still depend on the placed owner.
    // The dense comparison also stores its components and links here.
    rows: native::TopologyTemplate,
}

struct Completed {
    references: References,
    topology: native::SharedTopology,
}

impl Completed {
    fn matches(&self, draft: &Assembly, refs: &References) -> bool {
        self.references == *refs
            && self.topology.resources == draft.rows.resources
            && self.topology.configured_numa == draft.rows.configured_numa
    }
}

pub(super) struct Templates {
    owners: BTreeMap<String, Assembly>,
    components: Components,
    links: Links,
    shared: bool,
}

impl Templates {
    pub(super) fn new(shared: bool) -> Self {
        Self {
            owners: BTreeMap::new(),
            components: Components::default(),
            links: Links::default(),
            shared,
        }
    }

    pub(super) fn push_component(&mut self, owner: String, component: native::TopologyComponent) {
        let entry = self.owners.entry(owner).or_insert_with(|| Assembly {
            references: self.shared.then(References::default),
            rows: native::TopologyTemplate::default(),
        });
        if let Some(refs) = &mut entry.references {
            refs.components.push(self.components.intern(component));
        } else {
            entry.rows.components.push(component);
        }
    }

    pub(super) fn push_link(&mut self, owner: &str, link: Link<'_>) {
        let entry = self
            .owners
            .get_mut(owner)
            .expect("the link has a topology owner");
        if let Some(refs) = &mut entry.references {
            refs.links.push(self.links.intern(link));
        } else {
            entry.rows.links.push(self.links.render(link));
        }
    }

    pub(super) fn contains_owner(&self, owner: &str) -> bool {
        self.owners.contains_key(owner)
    }

    pub(super) fn get_mut(&mut self, owner: &str) -> Option<&mut native::TopologyTemplate> {
        self.owners.get_mut(owner).map(|entry| &mut entry.rows)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.owners.is_empty()
    }

    #[cfg(test)]
    pub(super) fn owners(&self) -> impl Iterator<Item = &String> {
        self.owners.keys()
    }

    pub(super) fn set_forwarding(&mut self, components: &dyn ComponentLookup) {
        for (owner, draft) in &mut self.owners {
            let owner_bound = components.get(owner).map(|bound| &**bound);
            let part = |component: &native::TopologyComponent| {
                components.get(&component_path(owner, &component.id))
            };
            let chip = |component: &native::TopologyComponent| {
                part(component).is_some_and(|bound| is_switch_chip(bound))
            };
            let forwarding = |component: &native::TopologyComponent, chips| {
                part(component)
                    .map(|bound| component_forwards(bound, owner_bound, chips))
                    .unwrap_or(component.forwarding)
            };
            if let Some(refs) = &mut draft.references {
                let chips = refs
                    .components
                    .iter()
                    .filter(|&&id| chip(self.components.get(id)))
                    .count();
                for id in &mut refs.components {
                    let component = self.components.get(*id);
                    let selected = forwarding(component, chips);
                    if selected != component.forwarding {
                        let mut component = component.clone();
                        component.forwarding = selected;
                        *id = self.components.intern(component);
                    }
                }
            } else {
                let chips = draft.rows.components.iter().filter(|row| chip(row)).count();
                for component in &mut draft.rows.components {
                    component.forwarding = forwarding(component, chips);
                }
            }
        }
    }

    pub(super) fn retained_rows(&self) -> (usize, usize) {
        let components = if self.shared {
            self.components.rows.len()
        } else {
            self.owners
                .values()
                .map(|entry| entry.rows.components.len())
                .sum()
        };
        let links = if self.shared {
            self.links.rows.len()
        } else {
            self.owners
                .values()
                .map(|entry| entry.rows.links.len())
                .sum()
        };
        (components, links)
    }

    pub(super) fn link_work(&self) -> (usize, usize) {
        let occurrences = self
            .owners
            .values()
            .map(|entry| {
                entry
                    .references
                    .as_ref()
                    .map_or(entry.rows.links.len(), |refs| refs.links.len())
            })
            .sum();
        (self.links.rendered, occurrences)
    }

    pub(super) fn complete(self) -> impl Iterator<Item = (String, native::SharedTopology, bool)> {
        let mut shared = HashMap::<u64, Vec<Completed>>::new();
        let mut dense = native::TopologyInterner::default();
        // Only row references are needed after assembly. The value lookup
        // can be released before allocating the complete template bodies.
        let components = self.components.rows;
        let links = self.links.rows;
        self.owners.into_iter().map(move |(owner, mut draft)| {
            let Some(refs) = &draft.references else {
                return (owner, dense.intern(draft.rows.into()), true);
            };
            let mut hash = DefaultHasher::new();
            draft.hash(&mut hash);
            let bucket = shared.entry(hash.finish()).or_default();
            if let Some(existing) = bucket.iter().find(|row| row.matches(&draft, refs)) {
                return (owner, existing.topology.clone(), false);
            }
            let references = draft.references.take().expect("checked shared assembly");
            draft.rows.components = references
                .components
                .iter()
                .map(|&id| (*components[id]).clone())
                .collect();
            draft.rows.links = references
                .links
                .iter()
                .map(|&id| links[id].1.clone())
                .collect();
            let topology = native::SharedTopology::from(draft.rows);
            bucket.push(Completed {
                references,
                topology: topology.clone(),
            });
            (owner, topology, true)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalized_templates_share_only_the_complete_ordered_body() {
        let collect = |shared| {
            let mut templates = Templates::new(shared);
            for owner in ["a", "b", "c", "d", "e", "f", "g", "h", "i"] {
                let component = |id| {
                    serde_json::from_value(json!({
                        "id": id, "kind": "component", "ports": ["x", "y"]
                    }))
                    .unwrap()
                };
                templates.push_component(owner.to_owned(), component("one"));
                templates.push_component(owner.to_owned(), component("two"));
                let mut links = [
                    Link {
                        relation: "export",
                        from: ("one", "x"),
                        to: ("two", "y"),
                        medium: "interface_export",
                        bidirectional: true,
                    },
                    Link {
                        relation: "wire",
                        from: ("one", "y"),
                        to: ("two", "x"),
                        medium: "jtag",
                        bidirectional: true,
                    },
                ];
                match owner {
                    "c" => links.swap(0, 1),
                    "d" => links[0].from.1 = "y",
                    "e" => {
                        templates.get_mut(owner).unwrap().configured_numa =
                            Some(native::ConfiguredNumaTopology {
                                sockets: vec![],
                                domains: vec![],
                                caches: vec![],
                            });
                    }
                    "f" => links[0].to.1 = "x",
                    "g" => links[0].medium = "jtag",
                    "h" => links[0].bidirectional = false,
                    "i" => links[0].relation = "attachment",
                    _ => {}
                }
                for link in links {
                    templates.push_link(owner, link);
                }
            }
            {
                assert_eq!(templates.retained_rows().1, if shared { 7 } else { 18 });
                assert_eq!(templates.link_work(), (if shared { 7 } else { 18 }, 18));
            }
            let complete: Vec<_> = templates.complete().collect();
            let built = complete.iter().map(|(_, _, new)| *new).collect::<Vec<_>>();
            let rows = complete
                .into_iter()
                .map(|(owner, template, _)| (owner, serde_json::to_value(template).unwrap()))
                .collect::<Vec<_>>();
            (rows, built)
        };
        let (reference, _) = collect(false);
        let (normalized, built) = collect(true);
        assert_eq!(normalized, reference);
        assert_eq!(normalized[0].1["links"][0]["id"], "one/export/x");
        assert_eq!(normalized[0].1["links"][1]["id"], "one/wire/y");
        assert_eq!(
            built,
            [true, false, true, true, true, true, true, true, true]
        );
    }
}
