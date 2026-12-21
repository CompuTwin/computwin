//! The accepted hop-bound evidence stored on the declaring term.
use super::ExactStats;
use crate::build::domains::ClaimSet;
use crate::model_store::HOP_BOUNDS_FACT;
use crate::term_graph::TermGraphs;
use anyhow::{Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::constraints::{
    ConstraintObligation, ConstraintOrigin, ConstraintProperty, ConstraintValue, ObjectKind,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Placements sharing this result. Each run is `[parent term, first cell, end cell)`.
/// A dense fact covers `representative + n * stride` in mixed-radix order.
/// For a sparse fact the outer run is an envelope. Use `HopFact::covered_ordinal`
/// to read its actual selected ranks, when the retained evidence supplies them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HopContext {
    pub runs: Vec<[u32; 3]>,
    #[serde(with = "count")]
    pub representative: u128,
    #[serde(with = "count")]
    pub stride: u128,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub root_slots: Vec<HopRootSlots>,
}

/// One affine span of selected root cells. `first` is relative to the
/// containing root run. `end_rank` is cumulative and exclusive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HopRootSlots {
    pub first: u32,
    pub step: u32,
    pub end_rank: u32,
}

fn run_product(runs: &[[u32; 3]]) -> Option<u128> {
    runs.iter().try_fold(1u128, |product, [_, first, end]| {
        let width = end.checked_sub(*first)?;
        (width > 0).then_some(())?;
        product.checked_mul(u128::from(width))
    })
}

impl HopContext {
    fn sparse_width(&self, instances: u128) -> Option<u32> {
        let ([_, first, end], suffix) = self.runs.split_first()?;
        let width = end.checked_sub(*first)?;
        (instances > 0
            && instances < u128::from(width)
            && run_product(suffix)? == self.stride
            && self.representative < self.stride)
            .then_some(width)
    }
}

/// The skeleton's size and, for a pivot search, the work it performed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkeletonEvidence {
    pub hubs: usize,
    pub classes: usize,
    pub groups: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<ExactStats>,
}

/// How the accepted cap was established. A lower-bound witness names the
/// measured pair, and `Measured` requires a matching upper bound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum HopProof {
    Measured {
        diameter: u32,
        endpoints: [String; 2],
    },
    CertifiedBound {
        observed_lower_bound: u32,
        certified_upper_bound: u32,
        endpoints: [String; 2],
    },
    SkeletonCertificate {},
    ConnectivityCertificate {},
}

/// The clauses behind a finding. Membership is represented by the model's
/// domain declarations, so a projected pin list is not part of this evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HopClause {
    pub target: String,
    pub kind: ObjectKind,
    pub property: ConstraintProperty,
    pub origins: Vec<ConstraintOrigin>,
    pub is_default: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authored_cap: Option<u64>,
}

impl From<&ConstraintObligation> for HopClause {
    fn from(clause: &ConstraintObligation) -> Self {
        Self {
            target: clause.target.clone(),
            kind: clause.kind,
            property: clause.property,
            origins: clause.origins.clone(),
            is_default: clause.is_default,
            scope: clause.scope.clone(),
            authored_cap: match (&clause.property, &clause.value) {
                (ConstraintProperty::MaxHopCount, ConstraintValue::Unsigned(cap)) => Some(*cap),
                _ => None,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HopFact {
    /// Position in the effective bounds, which also orders first failures.
    pub order: usize,
    pub scope: String,
    pub max: u32,
    pub origins: String,
    pub clauses: Vec<HopClause>,
    pub context: HopContext,
    #[serde(with = "count")]
    pub instances: u128,
    #[serde(with = "count")]
    pub terminals: u128,
    pub proof: HopProof,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skeleton: Option<SkeletonEvidence>,
}

impl HopFact {
    /// The mixed-radix ordinal of the selected placement at `rank`.
    /// Older sparse envelopes do not identify their selected placements.
    pub fn covered_ordinal(&self, rank: u128) -> Option<u128> {
        if rank >= self.instances {
            return None;
        }
        let context = &self.context;
        let root = if context.root_slots.is_empty() {
            if context.stride.checked_mul(self.instances)? != run_product(&context.runs)?
                || context.representative >= context.stride
            {
                return None;
            }
            rank
        } else {
            let width = context.sparse_width(self.instances)?;
            let rank = u32::try_from(rank).ok()?;
            let at = context
                .root_slots
                .partition_point(|span| span.end_rank <= rank);
            let span = context.root_slots.get(at)?;
            let start = at
                .checked_sub(1)
                .map_or(0, |at| context.root_slots[at].end_rank);
            let offset = span
                .first
                .checked_add(span.step.checked_mul(rank.checked_sub(start)?)?)?;
            (offset < width).then_some(u128::from(offset))?
        };
        context
            .representative
            .checked_add(root.checked_mul(context.stride)?)
    }
}

#[derive(Debug, Clone, Default)]
pub struct HopFacts {
    by_term: BTreeMap<TermKey, Vec<HopFact>>,
}

impl HopFacts {
    pub(super) fn push(
        &mut self,
        set: &ClaimSet,
        index: usize,
        domain: usize,
        proof: HopProof,
        skeleton: Option<SkeletonEvidence>,
    ) -> Result<()> {
        let bound = &set.bounds[index];
        let context = set
            .bound_contexts
            .get(index)
            .context("a hop bound lost its declaring placement context")?;
        let root = context.root_group();
        let root_slots = root
            .filter(|(group, _)| group.is_sparse())
            .map(|(group, _)| {
                group
                    .root_slot_runs()
                    .map(|(first, step, end_rank)| HopRootSlots {
                        first,
                        step,
                        end_rank,
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.by_term
            .entry(context.owner)
            .or_default()
            .push(HopFact {
                order: index,
                scope: bound.scope.clone(),
                max: bound.max,
                origins: bound.origins.clone(),
                clauses: super::hop_clauses(bound).map(HopClause::from).collect(),
                context: HopContext {
                    runs: context
                        .runs
                        .iter()
                        .map(|hop| [hop.parent.0, hop.run.start, hop.run.end])
                        .collect(),
                    // The label and hop proof name the selected witness.
                    // The context continues to start at the first covered
                    // ordinal, with any sparse root slots carried separately.
                    representative: if root.is_some() {
                        context.representative % context.stride
                    } else {
                        context.representative
                    },
                    stride: context.stride,
                    root_slots,
                },
                instances: set.bound_weight(index),
                terminals: set.len(domain),
                proof,
                skeleton,
            });
        Ok(())
    }

    pub fn write_to(&self, graph: &mut TermGraphs) -> Result<()> {
        self.write_to_layout(graph, true)
    }

    pub(crate) fn write_to_layout(
        &self,
        graph: &mut TermGraphs,
        sparse_members: bool,
    ) -> Result<()> {
        for (&term, facts) in &self.by_term {
            let legacy = (!sparse_members
                && facts.iter().any(|fact| !fact.context.root_slots.is_empty()))
            .then(|| {
                let mut rows = facts.clone();
                for row in &mut rows {
                    row.context.root_slots.clear();
                }
                rows
            });
            let bytes = fabric_model::canonical_json::to_vec(legacy.as_deref().unwrap_or(facts))?;
            graph.set_term_fact(
                i64::from(term.0),
                HOP_BOUNDS_FACT,
                String::from_utf8(bytes)?,
            );
        }
        Ok(())
    }
}

// A placement product can exceed a JSON `u64`, even when its run box is small.
mod count {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &u128, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u128, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}
