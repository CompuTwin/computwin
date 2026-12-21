//! Verify the named cut of a whole-domain partition with internal switch islands.

use anyhow::{ensure, Context, Result};
use fabric_analysis::check_summary::{self as cs, CutComponent, CutSummary};
use fabric_engine::{
    build::domains::{domain_member_prefix, DomainSummary},
    model_store::StoredModel,
    term_graph::{
        connectivity::{Engine, Kind, LocalGraph, TermId, KIND_ENDPOINT, KIND_VERTEX},
        local_graph::{LocalGraphs, Path, PhysicalKind, VClass},
    },
};
use std::collections::{BTreeMap, BTreeSet};

/// One ordinary packet switch per owner. NVSwitches count as partition
/// components but are excluded from the flat cut's named owner lists.
pub(super) const PACKET_OWNER: Kind = 7;
const CHECK: &str = "graph.no_partitions";

#[derive(Default)]
pub(super) struct PacketOwners(BTreeSet<TermId>);

impl PacketOwners {
    pub(super) fn mark(&self, graph: &LocalGraphs, terms: &mut [LocalGraph]) -> bool {
        for &term in &self.0 {
            let graph_term = &mut terms[term];
            let own = graph.own_vertices[term] as usize;
            let crossbars = graph.info[term][..own]
                .iter()
                .filter(|vertex| {
                    vertex.physical_kind == PhysicalKind::Crossbar
                        && vertex.class == VClass::Switching
                })
                .count();
            if !graph_term.children.is_empty() || crossbars != 1 {
                return false;
            }
            let mut local = graph_term.clone();
            local.ports.clear();
            let proof = Engine::default().summarize(&[local], 0, &[]);
            let mut components = proof.closed_by_counts.iter().filter_map(|(counts, count)| {
                counts
                    .get(&(KIND_VERTEX, 0))
                    .map(|vertices| (*vertices, *count))
            });
            if components.next() != Some((u128::from(graph.own_vertices[term]), 1))
                || components.next().is_some()
            {
                return false;
            }
        }
        for &term in &self.0 {
            terms[term].weights.push((0, PACKET_OWNER, 0, 1));
        }
        true
    }

    pub(super) fn insert(&mut self, term: TermId) {
        self.0.insert(term);
    }

    fn contains(&self, term: TermId) -> bool {
        self.0.contains(&term)
    }

    // Cut ranking requires only names at or before the last reported
    // component's first switch. Reuse the same containment mask for each
    // repeated type so unrelated switch islands are never visited.
    fn earliest(&self, graph: &LocalGraphs, last: &str) -> BTreeMap<String, Path> {
        fn holds(
            owners: &PacketOwners,
            graph: &LocalGraphs,
            term: TermId,
            memo: &mut BTreeMap<TermId, bool>,
        ) -> bool {
            if let Some(&value) = memo.get(&term) {
                return value;
            }
            let value = owners.contains(term)
                || graph.terms[term]
                    .children
                    .iter()
                    .any(|p| holds(owners, graph, p.term, memo));
            memo.insert(term, value);
            value
        }
        struct Walk<'a> {
            graph: &'a LocalGraphs,
            owners: &'a PacketOwners,
            last: &'a str,
            memo: BTreeMap<TermId, bool>,
            names: BTreeMap<String, Path>,
        }
        impl Walk<'_> {
            fn descend(&mut self, term: TermId, name: &mut String, path: &mut Path) {
                if name.as_str() > self.last {
                    return;
                }
                if self.owners.contains(term) {
                    self.names.insert(name.clone(), path.clone());
                    // A proved owner is a leaf of the local graph.
                    return;
                }
                for (cell, part) in self.graph.cell_names[term].iter().enumerate() {
                    let child = self.graph.cell_child[term][cell];
                    if !holds(self.owners, self.graph, child, &mut self.memo) {
                        continue;
                    }
                    let len = name.len();
                    if len != 0 {
                        name.push('/');
                    }
                    name.push_str(part);
                    path.push(self.graph.cell_at[term][cell]);
                    self.descend(child, name, path);
                    path.pop();
                    name.truncate(len);
                }
            }
        }
        let mut walk = Walk {
            graph,
            owners: self,
            last,
            memo: BTreeMap::new(),
            names: BTreeMap::new(),
        };
        walk.descend(graph.root, &mut String::new(), &mut Path::new());
        walk.names
    }
}

/// Verify the stored device lists as witnesses. The census independently
/// proves the number of owners in each component, and a typed membership
/// probe proves every named owner. A lexical prefix proves sample ranking.
pub(super) fn verify(
    stored: &StoredModel,
    graph: &LocalGraphs,
    terms: &[LocalGraph],
    connections: &super::DomainConnections<'_>,
    owners: &PacketOwners,
    domains: &[DomainSummary],
    owner_counts: &[u128],
    words: fabric_model::domain_words::Vocabulary,
) -> Result<CutSummary> {
    let saved = stored
        .checks
        .iter()
        .find(|row| row["check_name"] == CHECK)
        .context("missing stored graph.no_partitions finding")?;
    let listed = saved["details"]["cut"]["listed"]
        .as_array()
        .context("graph.no_partitions has no stored cut witnesses")?;
    ensure!(
        listed.len() == domains.len().min(cs::CUT_COMPONENTS),
        "graph.no_partitions has the wrong number of cut witnesses"
    );
    let mut names = BTreeMap::new();
    let mut claims: Vec<Vec<String>> = Vec::new();
    for row in listed {
        let devices: Vec<String> = serde_json::from_value(row["devices"].clone())
            .context("graph.no_partitions has malformed switch witnesses")?;
        ensure!(
            !devices.is_empty() && devices.windows(2).all(|pair| pair[0] < pair[1]),
            "graph.no_partitions has unordered or empty switch witnesses"
        );
        for name in &devices {
            let resolved = graph
                .resolve_scope(name)
                .with_context(|| format!("graph.no_partitions names an unknown switch {name}"))?;
            ensure!(
                owners.contains(resolved.term)
                    && graph.name_of(&resolved.path) == *name
                    && names.insert(name.clone(), resolved.path).is_none(),
                "graph.no_partitions names a noncanonical or duplicate switch {name}"
            );
        }
        claims.push(devices);
    }
    let last = &claims
        .last()
        .context("graph.no_partitions has no witness")?[0];
    names.extend(owners.earliest(graph, last));
    fabric_model::stage_timing::mark("validate_saved_partition_owner_prefix");

    let memberships = match connections {
        super::DomainConnections::Wiring(wiring) => names
            .values()
            .map(|path| {
                wiring
                    .switch_domains(&stored.model, path)
                    .context("partition switch has no physical device site")
                    .map(<[u32]>::to_vec)
            })
            .collect::<Result<Vec<_>>>()?,
        super::DomainConnections::Routes(_, _) => {
            let addressed: Vec<_> = names.values().map(|path| (path.as_slice(), 0)).collect();
            Engine::default().probe_component_domains(
                terms,
                graph.root,
                &[],
                &addressed,
                KIND_ENDPOINT,
            )
        }
    };
    let mut domain_of = BTreeMap::new();
    for (name, membership) in names.keys().zip(memberships) {
        let domain = match membership.as_slice() {
            [domain] if (*domain as usize) < domains.len() => *domain as usize,
            [] => anyhow::bail!("graph.no_partitions names a switch outside the declared domains"),
            _ => anyhow::bail!("graph.no_partitions has an ambiguous switch witness {name}"),
        };
        domain_of.insert(name.as_str(), domain);
    }

    fabric_model::stage_timing::mark("validate_saved_partition_membership_probes");
    let mut selected = BTreeSet::new();
    let mut primary: Vec<_> = domains.iter().map(|class| class.members).collect();
    primary.sort_unstable_by(|a, b| b.cmp(a));
    let mut verified = Vec::new();
    for (index, devices) in claims.into_iter().enumerate() {
        let domain = domain_of[devices[0].as_str()];
        let members = domains[domain].members;
        ensure!(
            selected.insert(domain)
                && devices.len() as u128 == owner_counts[domain]
                && devices
                    .iter()
                    .all(|name| domain_of[name.as_str()] == domain)
                && members == primary[index],
            "graph.no_partitions has a wrong or incomplete cut owner list"
        );
        let member_sample = domain_member_prefix(&stored.model, domain, 0, cs::CUT_MEMBER_DETAILS)?;
        verified.push(CutComponent {
            devices,
            member_count: usize::try_from(members)?,
            member_sample,
        });
    }
    let last = verified
        .last()
        .context("graph.no_partitions has no verified witness")?;
    ensure!(
        verified.windows(2).all(|pair| {
            pair[0].member_count > pair[1].member_count
                || (pair[0].member_count == pair[1].member_count
                    && pair[0].devices < pair[1].devices)
        }) && domain_of.iter().all(|(name, &domain)| {
            selected.contains(&domain)
                || domains[domain].members < last.member_count as u128
                || *name > last.devices[0].as_str()
        }),
        "graph.no_partitions cut witnesses have the wrong rank"
    );
    Ok(CutSummary {
        total: domains.len(),
        listed: verified,
        devices_word: words.devices,
        members_word: words.members,
    })
}
