//! Authored clause presence and origins for the existing typed local placement frames.
use crate::model_store::StoredModel;
use crate::placement_frame::Frame;
use crate::term_graph::Val;
use anyhow::{Context, Result};
use fabric_model::normalized::{Model, RowKey, Table, TermKey, REL};
use fabric_verilog::constraints::{
    ConstraintObligation, ConstraintOrigin, ConstraintProperty as P, ConstraintValue, ObjectKind,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub(crate) use crate::model_store::PLACEMENT_FRAME_CONSTRAINTS_FACT as FACT;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    row: String,
    property: P,
    block_scoped: bool,
    is_default: bool,
    origins: Vec<ConstraintOrigin>,
}

impl Source {
    fn value(&self, model: &Model, term: TermKey) -> Result<ConstraintValue> {
        let row = model
            .rows
            .get(&RowKey {
                term,
                table: Table::PlacementFrames,
                key: self.row.clone(),
            })
            .with_context(|| format!("missing typed placement frame {}", self.row))?;
        let Frame {
            offset_mm,
            rotation_udeg,
            axes,
        } = crate::normalize::frame_of_value(row)?;
        match self.property {
            P::PositionMm => Ok(ConstraintValue::PositionMm {
                coordinates: offset_mm,
            }),
            P::RotationDeg if axes.is_none() => Ok(ConstraintValue::RotationUdeg { rotation_udeg }),
            P::OrientationAxes => {
                let axes = axes.context("typed placement frame has no orientation axes")?;
                Ok(ConstraintValue::OrientationAxes {
                    x_axis: axes.x,
                    y_axis: axes.y,
                })
            }
            _ => anyhow::bail!(
                "invalid property {} of a placement frame source",
                self.property.name()
            ),
        }
    }
}

pub(crate) fn disclosure(stored: &StoredModel) -> Result<Option<Value>> {
    let mut terms = Vec::new();
    let mut count = 0u128;
    for row in stored.graph.rows("term_fact") {
        let [Val::Int(term), Val::Text(name), Val::Text(text)] = row.as_slice() else {
            continue;
        };
        if name != FACT {
            continue;
        }
        let term = TermKey(u32::try_from(*term)?);
        let instances = stored
            .model
            .placement_counts
            .get(&term)
            .copied()
            .context("unknown placement frame term")?;
        let first_placement = if term == stored.model.root {
            String::new()
        } else {
            stored
                .model
                .family_path_at(term, 0)?
                .context("placement frame term has no placement")?
        };
        let mut obligations = Vec::new();
        for source in serde_json::from_str::<Vec<Source>>(text)? {
            let target = if term == stored.model.root {
                source.row.as_str()
            } else {
                source
                    .row
                    .strip_prefix(REL)
                    .and_then(|tail| tail.strip_prefix('/'))
                    .context("placement frame row has no relative target")?
            };
            obligations.push(ConstraintObligation {
                target: target.to_owned(),
                kind: ObjectKind::Cell,
                property: source.property,
                value: source.value(&stored.model, term)?,
                origins: source.origins,
                is_default: source.is_default,
                scope: source.block_scoped.then(String::new),
            });
        }
        count = instances
            .checked_mul(obligations.len() as u128)
            .and_then(|weight| count.checked_add(weight))
            .context("placement frame obligation count overflow")?;
        terms.push(json!({"term":term.0,"first_placement":first_placement,"instances":instances.to_string(),"obligations":obligations}));
    }
    Ok((!terms.is_empty()).then(
        || json!({"coverage":"authoring_terms","obligation_count":count.to_string(),"terms":terms}),
    ))
}
