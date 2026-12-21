//! Locate and rank stored NIC domain members without listing a placement.

use anyhow::{ensure, Context, Result};
use fabric_model::domain_words::MemberKind;
use fabric_model::normalized::{Model, TermKey};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use super::super::constraints::{cell_index, render_chain_in, resolve_through};
use super::super::ids::Chain;
use super::super::placement_runs::{count, ordinal_of};
use super::super::wiring::Structure;
use super::super::LocalCell;
use super::{domain_classes, merge_boxes, stored_domain_member_kinds, DomainListing, RunContext};

pub struct PacketDomains {
    listing: DomainListing,
    members: Vec<Vec<MemberBox>>,
    count: usize,
}

pub struct PacketDomainSelection {
    pub domain: u32,
    pub members: usize,
    pub senders: Vec<u32>,
}

struct MemberBox {
    tail: String,
    levels: RunContext,
    ordered: Vec<Vec<LocalCell>>,
    members: u128,
}

impl PacketDomains {
    /// Prove that declared boxes partition the compact catalog's NIC vertices.
    /// The current rank proof admits one packet body per base term.
    pub fn read(stored: &crate::model_store::StoredModel, nic_count: u32) -> Result<Option<Self>> {
        let model = &stored.model;
        if model.terms.values().any(|term| term.variant_of.is_some()) {
            return Ok(None);
        }
        let classes = domain_classes(model, model)?;
        if classes.is_empty() {
            return Ok(None);
        }
        let kinds = stored_domain_member_kinds(stored)?;
        if (0..classes.len()).any(|index| {
            kinds
                .get(&index)
                .and_then(Option::as_ref)
                .is_none_or(|kinds| !kinds.iter().eq([&MemberKind::Nic]))
        }) {
            return Ok(None);
        }
        let mut all = BTreeMap::<(String, Vec<TermKey>), Vec<RunContext>>::new();
        let mut members = Vec::new();
        let mut covered = 0u128;
        for (_, _, entries, instances, context, _) in classes {
            let boxes = merge_boxes(entries);
            let mut local = Vec::new();
            for (tail, levels) in boxes {
                let cells = count(&levels);
                let mut global = context.clone();
                global.extend_from_slice(&levels);
                let key = (tail.clone(), global.iter().map(|hop| hop.parent).collect());
                let same_ending = all.entry(key).or_default();
                if same_ending.iter().any(|known| {
                    known.iter().zip(&global).all(|(left, right)| {
                        left.run.start < right.run.end && right.run.start < left.run.end
                    })
                }) {
                    return Ok(None);
                }
                same_ending.push(global);
                covered = covered
                    .checked_add(
                        cells
                            .checked_mul(instances)
                            .context("packet domain member count overflow")?,
                    )
                    .context("packet domain member count overflow")?;
                let mut ordered = Vec::with_capacity(levels.len());
                for hop in &levels {
                    let mut names: Vec<_> = (hop.run.start..hop.run.end)
                        .map(|index| {
                            let cell = LocalCell(index);
                            (model.render_cell(hop.parent, cell), cell)
                        })
                        .collect();
                    let prefixes: BTreeSet<_> =
                        names.iter().map(|(name, _)| name.as_str()).collect();
                    if prefixes.len() != names.len()
                        || prefixes.iter().any(|name| {
                            name.match_indices('/')
                                .any(|(at, _)| prefixes.contains(&name[..at]))
                        })
                    {
                        return Ok(None);
                    }
                    // Compare complete cell prefixes as they appear in a
                    // terminal label, including the following separator.
                    names.sort_unstable_by(|left, right| {
                        left.0
                            .bytes()
                            .chain([b'/'])
                            .cmp(right.0.bytes().chain([b'/']))
                    });
                    ordered.push(names.into_iter().map(|(_, cell)| cell).collect());
                }
                local.push(MemberBox {
                    tail,
                    levels,
                    ordered,
                    members: cells,
                });
            }
            members.push(local);
        }
        if covered != u128::from(nic_count) {
            return Ok(None);
        }
        let listing = DomainListing::for_report(model)?;
        let count = usize::try_from(listing.count()).context("too many packet domains")?;
        Ok(Some(Self {
            listing,
            members,
            count,
        }))
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub(crate) fn population_classes(&self) -> impl Iterator<Item = (u128, u128)> + '_ {
        self.listing
            .classes
            .iter()
            .map(|class| (class.members, class.count))
    }

    /// Materialize the required pairs' operands only after the caller has
    /// checked its exact work limit. Singleton domains contribute to the
    /// report's ordinal and count, but need no named member list.
    pub(crate) fn ranked_pair_domains(
        &self,
        model: &Model,
        nic_of: impl Fn(&str) -> Option<usize>,
    ) -> Result<Option<Vec<(u32, Vec<usize>)>>> {
        let count: u128 = self
            .population_classes()
            .filter(|&(members, _)| members > 1)
            .map(|(_, copies)| copies)
            .sum();
        let listed = self
            .listing
            .first_matching(model, usize::try_from(count)?, |size| size > 1)?;
        let mut domains = Vec::with_capacity(listed.len());
        for domain in listed {
            let rank = self.domain_rank(model, &domain.reference.name)?;
            if domains
                .last()
                .is_some_and(|&(previous, _)| previous >= rank)
            {
                return Ok(None);
            }
            let mut names = Vec::with_capacity(usize::try_from(domain.members)?);
            for group in &self.members[domain.position.0] {
                names.extend(
                    (0..group.members).map(|i| group.path_at(model, &domain.reference.address, i)),
                );
            }
            // GraphIR preserves the authored domain member vector, which is
            // naturally ordered even though its inferred scope uses vertex order.
            names.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
            let Some(members) = names
                .iter()
                .map(|name| nic_of(name))
                .collect::<Option<Vec<_>>>()
            else {
                return Ok(None);
            };
            domains.push((rank, members));
        }
        Ok(Some(domains))
    }

    fn domain_rank(&self, model: &Model, name: &str) -> Result<u32> {
        let domain: u128 = self
            .listing
            .classes
            .iter()
            .map(|other| {
                let (mut lo, mut hi) = (0, other.count);
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    let candidate = other.reference(model, other.ordered_instance(mid)).name;
                    if candidate.as_str() < name {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                lo
            })
            .sum();
        u32::try_from(domain).context("packet domain rank overflow")
    }

    pub fn select(
        &self,
        model: &Model,
        target: &str,
        limit: usize,
        rank: impl Fn(&str) -> Option<u32>,
    ) -> Result<Option<PacketDomainSelection>> {
        let mut cache = HashMap::new();
        let resolved = resolve_through(model, model.root, target, &mut |term| {
            Ok(Arc::clone(
                cache
                    .entry(term)
                    .or_insert_with(|| Arc::new(cell_index(model, term))),
            ))
        })?;
        let (chain, tail) = resolved.as_ref().map_or((&[][..], target), |resolved| {
            (resolved.chain.as_slice(), resolved.tail.as_str())
        });
        let found = self
            .listing
            .classes
            .iter()
            .enumerate()
            .find_map(|(class, info)| {
                let first = info.context.len();
                let instance = ordinal_of(&info.context, chain.get(..first)?)?;
                self.members[class]
                    .iter()
                    .any(|member| {
                        member.tail == tail && ordinal_of(&member.levels, &chain[first..]).is_some()
                    })
                    .then_some((class, instance))
            });
        let Some((class, instance)) = found else {
            return Ok(None);
        };
        let info = &self.listing.classes[class];
        let reference = info.reference(model, instance);
        let domain = self.domain_rank(model, &reference.name)?;
        let mut heads = BTreeSet::new();
        let boxes = &self.members[class];
        let rank_at = |group: usize, at: u128| -> Result<u32> {
            let member = boxes[group].path_at(model, &reference.address, at);
            rank(&member).with_context(|| format!("unknown packet terminal '{member}'"))
        };
        for (group, member) in boxes.iter().enumerate() {
            if member.members > 0 {
                heads.insert((rank_at(group, 0)?, group, 0));
            }
        }
        let mut senders = Vec::new();
        let destination = rank(target).context("packet target has no canonical vertex rank")?;
        while senders.len() < limit {
            let Some((vertex, group, at)) = heads.pop_first() else {
                break;
            };
            if vertex != destination {
                senders.push(vertex);
            }
            if at + 1 < boxes[group].members && senders.len() < limit {
                let next = rank_at(group, at + 1)?;
                ensure!(
                    next > vertex,
                    "packet member box has nonincreasing vertex ranks"
                );
                heads.insert((next, group, at + 1));
            }
        }
        Ok(Some(PacketDomainSelection {
            domain,
            members: usize::try_from(info.members).context("packet domain size overflow")?,
            senders,
        }))
    }
}

impl MemberBox {
    fn path_at(&self, model: &Model, address: &str, mut ordinal: u128) -> String {
        let mut chain = Chain::with_capacity(self.levels.len());
        for (level, order) in self.levels.iter().zip(&self.ordered).rev() {
            let radix = order.len() as u128;
            chain.push((level.parent, order[(ordinal % radix) as usize]));
            ordinal /= radix;
        }
        chain.reverse();
        let relative = render_chain_in(model, &chain);
        super::join(address, &super::join(&relative, &self.tail))
    }
}
