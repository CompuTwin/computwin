use super::{Clause, Context, Pin, Specs};
use crate::build::{BuildCx, Chain};
use crate::term_graph::TermGraphs;
use crate::verilog_bandwidth::{BandwidthConstraints, CellMembership, MEMBERSHIP_ENCODING};
use crate::verilog_hops::TerminalBindingEvidence;
use anyhow::{ensure, Context as _, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::{
    constraints::ConstraintObligation, elaborate::Evidence, identity::HierarchyPath,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

pub(crate) const FACT: &str = "bandwidth_constraints";

/// One declaring term's authored scopes, selectors and resolved terminal bindings. Paths are
/// relative to a placement of that term. A scoped clause uses the empty path for its authoring
/// block, while a root clause retains no scope.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub membership: BandwidthConstraints,
    pub clauses: Vec<ConstraintObligation>,
}

impl Capture {
    pub(super) fn add_cell(
        &mut self,
        cx: &BuildCx<'_>,
        chain: &Chain,
        name: &str,
        hierarchy: bool,
        pins: impl Iterator<Item = String>,
    ) {
        self.membership
            .cells
            .entry(name.to_owned())
            .or_insert_with(|| {
                let &(parent, cell) = chain.last().expect("a member is a cell");
                let ids = cx.ids();
                let child = ids.child(parent, cell);
                let module = &cx.design().modules[ids.name(child)];
                CellMembership {
                    source: ids.block(parent).cells[cell.index()].source.clone(),
                    hierarchy,
                    ports: module
                        .ports
                        .iter()
                        .map(|(name, port)| (name.clone(), port.bits.len()))
                        .collect(),
                    pins: pins.collect(),
                }
            });
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Facts(BTreeMap<TermKey, Capture>);

impl Facts {
    pub(super) fn capture_of(&mut self, term: TermKey) -> &mut Capture {
        self.0.entry(term).or_default()
    }

    pub(super) fn add(
        &mut self,
        cx: &BuildCx<'_>,
        specs: &Specs,
        scopes: &[Context],
        clauses: &[Clause<'_>],
        pins: &[Vec<Vec<Pin>>],
    ) {
        fn hierarchy_path(cx: &BuildCx<'_>, chain: &Chain) -> HierarchyPath {
            HierarchyPath(
                chain
                    .iter()
                    .flat_map(|&(term, cell)| &cx.ids().block(term).cells[cell.index()].segments)
                    .cloned()
                    .collect(),
            )
        }

        for scope in scopes {
            let path = hierarchy_path(cx, &scope.target);
            self.capture_of(scope.a)
                .membership
                .scopes
                .insert(path.canonical(), path);
        }
        for (clause, selected) in clauses.iter().zip(pins) {
            let capture = self.capture_of(clause.a);
            let mut authored = clause.ob.as_ref().clone();
            if clause.scoped {
                authored.scope = Some(String::new());
            }
            capture.clauses.push(authored);
            for pin in selected.iter().flatten() {
                let bound = specs.specs[pin.ty.0 as usize]
                    .as_ref()
                    .expect("a captured pin has a specification");
                capture
                    .membership
                    .pins
                    .entry(pin.selector.clone())
                    .or_insert_with(|| TerminalBindingEvidence {
                        owner: hierarchy_path(cx, &pin.chain),
                        interface: pin.interface.clone(),
                        position: pin.position,
                        hdl_index: pin.hdl_index,
                        terminal: bound.specification.terminals[pin.terminal as usize]
                            .id
                            .clone(),
                    });
            }
        }
    }

    pub(crate) fn make_portable(&mut self, root: &Path) -> Result<()> {
        for capture in self.0.values_mut() {
            if !capture.membership.cells.is_empty() {
                capture.membership.encoding = Some(MEMBERSHIP_ENCODING.to_owned());
            }
            for cell in capture.membership.cells.values_mut() {
                let (document, range) = cell
                    .source
                    .rsplit_once(':')
                    .context("aggregate member source has no location range")?;
                let label = fabric_verilog::project::project_relative(root, Path::new(document))
                    .context(
                        "aggregate member source cannot be represented as a project-relative path",
                    )?;
                cell.source = format!("{label}:{range}");
            }
        }
        Ok(())
    }

    pub(crate) fn member_sources(&self) -> Vec<String> {
        self.0
            .values()
            .flat_map(|capture| capture.membership.cells.values())
            .map(|cell| cell.source.clone())
            .collect()
    }

    pub(crate) fn validate_member_sources(&self, evidence: &Evidence) -> Result<()> {
        ensure!(
            self.0
                .values()
                .any(|capture| !capture.membership.cells.is_empty()),
            "aggregate member cell capture is missing"
        );
        for capture in self.0.values() {
            crate::verilog_bandwidth::validate_member_sources(&capture.membership, evidence)?;
        }
        Ok(())
    }

    pub(crate) fn write_to(&self, graph: &mut TermGraphs) -> Result<()> {
        for (term, capture) in &self.0 {
            let json = serde_json::to_string(&serde_json::to_value(capture)?)?;
            graph.set_term_fact(i64::from(term.0), FACT, json);
        }
        Ok(())
    }
}
