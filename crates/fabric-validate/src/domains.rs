//! What a reachability domain is made of, for the words of the graph checks (RT-ARCH-808).
//!
//! A domain is a set of terminals; the graph holds only their vertices. The checks that report on
//! domains must name the members and the conductors between them for what they are, and must say
//! whether the domain was authored or inferred. Both are derived here, in memory, from the model
//! the graph was built from, and nothing here is persisted.
//!
//! One rule keys the vocabulary: the protocol of the terminals the domain's members are
//! ([`Vocabulary::of`]). A compute NIC is a NIC whatever its protocol. No check has text of its
//! own for a kind of part.

use std::collections::{BTreeSet, HashMap, HashSet};

#[cfg(feature = "graph")]
use fabric_graph::{FabricGraph, NodeType};
pub use fabric_model::domain_words::{protocol_display, MemberKind, Vocabulary};
use fabric_model::FabricDef;

/// Whether the design wrote its reachability domains or the tool inferred them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DomainOrigin {
    /// The design names its domains (`create_network_domain`), so each is declared.
    Authored,
    /// The design names none; the tool made one domain of the connected NICs and one of each
    /// NIC that no cable reaches.
    Inferred,
}

impl DomainOrigin {
    /// The adjective a row uses for a domain of this origin.
    pub fn word(self) -> &'static str {
        match self {
            Self::Authored => "declared",
            Self::Inferred => "inferred",
        }
    }
}

/// One authored domain: its name and what its members are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainDescriptor {
    /// The authored name without the `domain:` prefix.
    pub name: String,
    pub kinds: BTreeSet<MemberKind>,
}

/// The descriptors of a design's domains. [`Default`] describes nothing: every domain of the
/// graph is then taken as declared, and its members are NICs or plain terminals by the graph's
/// own vertex types.
#[derive(Clone, Debug)]
pub struct DomainDescriptors {
    origin: DomainOrigin,
    authored: Vec<DomainDescriptor>,
    /// Member vertex path -> index into `authored`.
    domain_of: HashMap<String, usize>,
    /// Vertex paths of the members that supply the rest of their domain (a power feed's output).
    /// The graph keeps no direction, so the caller says which they are; none is a source when
    /// it says nothing.
    sources: HashSet<String>,
    /// The plane contracts that judge disjointness and the declared domains their derived
    /// planes cover (RT_PLANE_FROM_DOMAIN).
    accepted_isolation: Vec<(String, Vec<String>)>,
    /// The plane contracts' verdict facts: the single points of failure are judged against them
    /// (RT-ARCH-742, slice B).
    plane_contracts: Vec<fabric_model::isolation::ContractRecord>,
}

impl Default for DomainDescriptors {
    fn default() -> Self {
        Self {
            origin: DomainOrigin::Authored,
            authored: Vec::new(),
            domain_of: HashMap::new(),
            sources: HashSet::new(),
            accepted_isolation: Vec::new(),
            plane_contracts: Vec::new(),
        }
    }
}

impl DomainDescriptors {
    /// Describe the domains of `fabric`: authored ones by name and by the protocol of each
    /// member's terminal, or inferred ones (the design wrote none).
    pub fn from_fabric(fabric: &FabricDef) -> Self {
        if fabric.required_reachability_domains.is_empty() {
            return Self {
                origin: DomainOrigin::Inferred,
                ..Self::default()
            };
        }
        let members: HashSet<&str> = fabric
            .required_reachability_domains
            .values()
            .flatten()
            .map(String::as_str)
            .collect();
        let nics: HashSet<&str> = fabric.nic_port_paths().collect();
        let protocols = terminal_protocols(fabric, &members);
        let mut authored = Vec::new();
        let mut domain_of = HashMap::new();
        for (name, paths) in &fabric.required_reachability_domains {
            let mut kinds = BTreeSet::new();
            for path in paths {
                if nics.contains(path.as_str()) {
                    kinds.insert(MemberKind::Nic);
                } else if let Some(found) = protocols.get(path.as_str()) {
                    kinds.extend(found.iter().cloned().map(MemberKind::Protocol));
                }
                domain_of.insert(path.clone(), authored.len());
            }
            authored.push(DomainDescriptor {
                name: name.strip_prefix("domain:").unwrap_or(name).to_string(),
                kinds,
            });
        }
        Self {
            origin: DomainOrigin::Authored,
            authored,
            domain_of,
            sources: HashSet::new(),
            accepted_isolation: Vec::new(),
            plane_contracts: Vec::new(),
        }
    }

    /// Name the plane contracts that judge disjointness, as (contract, domain names of its
    /// derived planes). A short between declared domains that all belong to one such contract is
    /// the shared risk that contract accepts: its sharing is covered by the contract's
    /// RT_CONTRACT_ALLOW_SHARED, or listed in its findings at severity warning (RT-ARCH-812,
    /// RT-ARCH-742).
    pub fn with_accepted_isolation(
        mut self,
        contracts: impl IntoIterator<Item = (String, Vec<String>)>,
    ) -> Self {
        self.accepted_isolation.extend(contracts);
        self
    }

    /// Judge single points of failure against these plane contracts.
    pub fn with_plane_contracts(
        mut self,
        contracts: impl IntoIterator<Item = fabric_model::isolation::ContractRecord>,
    ) -> Self {
        self.plane_contracts.extend(contracts);
        self
    }

    /// The plane contracts' verdict facts.
    pub fn plane_contracts(&self) -> &[fabric_model::isolation::ContractRecord] {
        &self.plane_contracts
    }

    /// The contract and cut that judge a cable bridge: the first segment of the bridge's label
    /// (segments joined by ` -> `) that a contract records as a single-element cut.
    #[cfg(feature = "graph")]
    pub(crate) fn contract_cut(
        &self,
        label: &str,
    ) -> Option<(
        &fabric_model::isolation::ContractRecord,
        &fabric_model::isolation::ElementCut,
    )> {
        contract_cut_for_bridge(&self.plane_contracts, label)
    }

    /// The contract whose planes cover every domain of `names`, if one does.
    pub fn accepted_plane_contract(&self, names: &[String]) -> Option<&str> {
        self.accepted_isolation
            .iter()
            .find(|(_, domains)| names.iter().all(|name| domains.contains(name)))
            .map(|(contract, _)| contract.as_str())
    }

    /// Name the member vertices, by path, that are sources of their domain (the output of a
    /// power feed). A row can then tell a load that lost its source from one that did not.
    pub fn with_sources(mut self, sources: impl IntoIterator<Item = String>) -> Self {
        self.sources.extend(sources);
        self
    }

    /// Whether the member vertex at `path` was named a source.
    #[cfg(feature = "graph")]
    pub(crate) fn is_source(&self, path: &str) -> bool {
        self.sources.contains(path)
    }

    /// Descriptors for domains the tool inferred: nothing authored names them.
    pub fn inferred() -> Self {
        Self {
            origin: DomainOrigin::Inferred,
            ..Self::default()
        }
    }

    /// Descriptors for declared domains, each by name, member kinds and member vertex paths.
    pub fn declared(
        domains: impl IntoIterator<Item = (String, BTreeSet<MemberKind>, Vec<String>)>,
    ) -> Self {
        let mut described = Self::default();
        for (name, kinds, members) in domains {
            for member in members {
                described.domain_of.insert(member, described.authored.len());
            }
            described.authored.push(DomainDescriptor { name, kinds });
        }
        described
    }

    /// The authored domains in the order of the design's domain names.
    pub fn authored_domains(&self) -> &[DomainDescriptor] {
        &self.authored
    }

    pub fn origin(&self) -> DomainOrigin {
        self.origin
    }

    /// The name and vocabulary of the graph domain with these member vertices.
    #[cfg(feature = "graph")]
    pub(crate) fn describe(&self, graph: &FabricGraph, members: &[u32]) -> DomainView {
        let described = members
            .first()
            .and_then(|&member| graph.vertex(member))
            .and_then(|vertex| self.domain_of.get(vertex.path()))
            .map(|&index| &self.authored[index]);
        match described {
            Some(descriptor) => DomainView {
                name: Some(descriptor.name.clone()),
                vocabulary: Vocabulary::of(&descriptor.kinds),
            },
            None => {
                let mut kinds = BTreeSet::new();
                if members.iter().any(|&member| {
                    graph
                        .vertex(member)
                        .is_some_and(|vertex| vertex.node_type() == NodeType::ComputeNic)
                }) {
                    kinds.insert(MemberKind::Nic);
                }
                DomainView {
                    name: None,
                    vocabulary: Vocabulary::of(&kinds),
                }
            }
        }
    }
}

/// One graph domain as a row names it.
#[cfg(feature = "graph")]
#[derive(Clone, Debug)]
pub(crate) struct DomainView {
    pub name: Option<String>,
    pub vocabulary: Vocabulary,
}

/// `count` of this domain's members, as "4 NICs" or "recovery: 24 USB/JTAG endpoints".
#[cfg(feature = "graph")]
pub(crate) fn count_phrase(view: &DomainView, count: usize) -> String {
    let members = if count == 1 {
        view.vocabulary
            .members
            .strip_suffix('s')
            .unwrap_or(&view.vocabulary.members)
            .to_string()
    } else {
        view.vocabulary.members.clone()
    };
    match &view.name {
        Some(name) => format!("{name}: {count} {members}"),
        None => format!("{count} {members}"),
    }
}

/// At most `limit` items joined by commas, then "and N more".
#[cfg(feature = "graph")]
pub(crate) fn bounded_list(items: &[String], limit: usize) -> String {
    let mut text = items
        .iter()
        .take(limit)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if items.len() > limit {
        text.push_str(&format!(", and {} more", items.len() - limit));
    }
    text
}

/// The first `limit` of `sample` joined by commas, then "and N more" for the rest of the `total`.
/// `sample` is the first items of a list of `total`, at least `limit` of them when there are
/// that many; the words equal [`bounded_list`] of the whole list.
#[cfg(feature = "graph")]
pub(crate) fn bounded_sample(sample: &[String], total: usize, limit: usize) -> String {
    let mut text = sample
        .iter()
        .take(limit)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if total > limit {
        text.push_str(&format!(", and {} more", total - limit));
    }
    text
}

/// The protocols of the terminal each of `members` is, from the modes of the model's parts.
/// A terminal is a port of a component at `{owner}/{component}/{port}`, or the vertex of the
/// fabric port that a binding ties to a component port.
fn terminal_protocols<'a>(
    fabric: &FabricDef,
    members: &HashSet<&'a str>,
) -> HashMap<&'a str, BTreeSet<String>> {
    let mut found: HashMap<&'a str, BTreeSet<String>> = fabric
        .domain_terminal_protocols
        .iter()
        .filter_map(|(path, protocols)| {
            let &member = members.get(path.as_str())?;
            Some((member, protocols.iter().cloned().collect()))
        })
        .collect();
    let Some(view) = &fabric.internal_topology else {
        return found;
    };
    for instance in &view.instances {
        let components = &instance.topology.components;
        let mut record = |path: &str, component: &str, port: &str| {
            let Some(&member) = members.get(path) else {
                return;
            };
            if fabric.domain_terminal_protocols.contains_key(member) {
                return;
            }
            let Some(modes) = components
                .iter()
                .find(|candidate| candidate.id == component)
                .and_then(|candidate| candidate.port_modes.get(port))
            else {
                return;
            };
            found
                .entry(member)
                .or_default()
                .extend(modes.iter().map(|mode| mode.protocol.clone()));
        };
        for component in components {
            let base =
                fabric_model::internal_graph::component_path(&instance.owner_path, &component.id);
            for port in &component.ports {
                let path = format!("{base}/{}", fabric_model::identifier_escape::escape(port));
                record(&path, &component.id, port);
            }
        }
        for binding in &instance.bindings {
            if let Some(port) = binding.endpoint.port.as_deref() {
                record(&binding.fabric_port_path, &binding.endpoint.component, port);
            }
        }
    }
    found
}

/// The first physical segment whose loss is judged by a declared plane contract.
pub fn contract_cut_for_bridge<'a>(
    contracts: &'a [fabric_model::isolation::ContractRecord],
    label: &str,
) -> Option<(
    &'a fabric_model::isolation::ContractRecord,
    &'a fabric_model::isolation::ElementCut,
)> {
    label.split(" -> ").find_map(|segment| {
        contracts.iter().find_map(|contract| {
            ["assembly", "cable"]
                .into_iter()
                .find_map(|kind| contract.cut(kind, segment))
                .map(|cut| (contract, cut))
        })
    })
}
