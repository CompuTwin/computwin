//! Bounded Tcl provenance relative to captured structural IR, never HDL authentication.
use crate::{
    constraints::{evaluate_with_tool, ConstraintLimits},
    tcl_tool::{TclIdentity, TclTool},
};
use anyhow::{ensure, Context, Result};
use fabric_design::{
    capture::CapturedProject,
    constraints::{ConstraintObject, ConstraintProperty, ConstraintSet, ObjectKind},
    identity::{escape, HierarchyPath},
    project::Manifest,
    root::{RootLimits, StructuralRoot},
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Private, nonserializable result. It cannot grant checked model/certificate authority.
#[derive(Debug)]
pub struct TclReplay {
    identity: TclIdentity,
    binding_sha256: String,
}
impl TclReplay {
    pub fn scope(&self) -> &'static str {
        "captured_tcl_sibling_order_relative_to_structural_root"
    }
    pub fn interpreter(&self) -> &TclIdentity {
        &self.identity
    }
    /// Exact input binding for audit; this digest is not a certificate or source authentication.
    pub fn binding_sha256(&self) -> &str {
        &self.binding_sha256
    }
}

/// Tcl limits for replaying one captured project's constraints: the same
/// authored project budgets as the original constraint run (RT-ARCH-143).
pub fn replay_limits(manifest: &Manifest) -> ConstraintLimits {
    ConstraintLimits {
        enabled_properties: [ConstraintProperty::SiblingOrder].into_iter().collect(),
        ..ConstraintLimits::default()
    }
    .with_budgets(&manifest.resource_budgets)
}

/// Replay the currently supported sibling-order layer. Other properties fail closed.
/// Source capture and IR are still claims; hermetic Yosys replay is not performed here.
pub fn replay_sibling_order(
    root: &StructuralRoot,
    manifest: &Manifest,
    capture: &CapturedProject,
    claimed: &ConstraintSet,
    tool: &TclTool,
) -> Result<TclReplay> {
    let identity = tool.identity()?.clone();
    let scripts = capture.scripts(root, manifest)?;
    ensure!(
        !scripts.is_empty(),
        "Tcl replay requires declared captured scripts"
    );
    ensure!(
        claimed.domains.is_empty()
            && claimed
                .obligations
                .iter()
                .all(|o| o.property == ConstraintProperty::SiblingOrder && !o.is_default),
        "unsupported Tcl replay capability"
    );
    let objects = query_inventory_with_limits(root, RootLimits::default())?;
    let replayed = evaluate_with_tool(&objects, &scripts, &replay_limits(manifest), tool)?;
    ensure!(
        &replayed == claimed,
        "captured Tcl replay differs from claimed obligations or provenance"
    );
    let binding_sha256 = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(root, manifest, capture, claimed))?)
    );
    Ok(TclReplay {
        identity,
        binding_sha256,
    })
}

/// Independently derive the full selector namespace from validated typed IR.
/// No producer query rows, bound facts, defaults, or output model are inputs.
pub fn query_inventory(root: &StructuralRoot) -> Result<Vec<ConstraintObject>> {
    query_inventory_with_limits(root, RootLimits::default())
}

/// As `query_inventory`, admitting the root under caller-selected (for example
/// project-budgeted) limits.
pub fn query_inventory_with_limits(
    root: &StructuralRoot,
    limits: RootLimits,
) -> Result<Vec<ConstraintObject>> {
    root.validate_with_limits(limits)?;
    let design = &root.design;
    let top = HierarchyPath::default();
    let scopes = std::iter::once((&top, design.top.as_str())).chain(
        design
            .instances
            .iter()
            .map(|i| (&i.path, i.module_type.as_str())),
    );
    let mut objects = BTreeMap::new();
    for (scope, module_name) in scopes {
        let module = design
            .modules
            .get(module_name)
            .context("missing structural module")?;
        let prefix = scope.canonical();
        if !scope.0.is_empty() {
            insert(&mut objects, prefix.clone(), ObjectKind::Cell)?;
        }
        for (name, port) in &module.ports {
            let kind = if scope.0.is_empty() {
                ObjectKind::Port
            } else {
                ObjectKind::Pin
            };
            insert_range(
                &mut objects,
                &prefix,
                name,
                kind,
                port.offset,
                port.upto,
                port.bits.len(),
            )?;
        }
        for (name, net) in &module.netnames {
            let mut observer = false;
            for key in ["parameter", "localparam"] {
                if let Some(value) = net.attributes.get(key) {
                    let bits = value
                        .as_str()
                        .context("unsupported parameter observer encoding")?;
                    ensure!(
                        !bits.is_empty() && bits.bytes().all(|b| b == b'0' || b == b'1'),
                        "unsupported parameter observer encoding"
                    );
                    observer |= bits.contains('1');
                }
            }
            if !observer {
                insert_range(
                    &mut objects,
                    &prefix,
                    name,
                    ObjectKind::Net,
                    net.offset,
                    net.upto,
                    net.bits.len(),
                )?;
            }
        }
    }
    Ok(objects.into_values().collect())
}
fn insert(
    objects: &mut BTreeMap<(ObjectKind, String), ConstraintObject>,
    path: String,
    kind: ObjectKind,
) -> Result<()> {
    ensure!(
        objects.len() < 1_000_000,
        "independent selector inventory limit exceeded"
    );
    ensure!(
        objects
            .insert((kind, path.clone()), ConstraintObject::new(path, kind))
            .is_none(),
        "duplicate independent selector identity"
    );
    Ok(())
}
fn insert_range(
    objects: &mut BTreeMap<(ObjectKind, String), ConstraintObject>,
    scope: &str,
    name: &str,
    kind: ObjectKind,
    offset: i64,
    upto: u8,
    width: usize,
) -> Result<()> {
    ensure!(upto <= 1, "unsupported selector range direction");
    let path = if scope.is_empty() {
        escape(name)
    } else {
        format!("{scope}/{}", escape(name))
    };
    insert(objects, path.clone(), kind)?;
    // Both ascending and descending buses expose the same exact declared index set.
    for ordinal in 0..width {
        let index = offset
            .checked_add(i64::try_from(ordinal)?)
            .context("selector index overflow")?;
        insert(objects, format!("{path}[{index}]"), kind)?;
    }
    Ok(())
}
