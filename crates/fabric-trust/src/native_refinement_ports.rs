//! Independent fixed physical-pin checks over captured HDL attachment classes.
//! Pool selection and exported component terminals remain outside the parent checker.
use super::{Endpoint, NativeInventoryInputs};
use anyhow::{bail, ensure, Context, Result};
use fabric_design::{
    attachments::{Attachments, PortBit},
    constraints::{ConstraintProperty, ConstraintValue, ObjectKind},
    identity::{escape, HierarchyPath},
    ir::Port,
};
use std::collections::BTreeMap;

// Construct selectors from typed identities and ordered HDL bits. Never split a
// rendered path or interpret literal identifier brackets as an authored index.
fn selectors(
    scope: &HierarchyPath,
    name: &str,
    port: &Port,
    ordinal: usize,
) -> Result<Vec<String>> {
    let prefix = scope.canonical();
    let path = if prefix.is_empty() {
        escape(name)
    } else {
        format!("{prefix}/{}", escape(name))
    };
    let position = if port.upto == 0 {
        ordinal
    } else {
        port.bits.len() - 1 - ordinal
    };
    let index = port
        .offset
        .checked_add(i64::try_from(position)?)
        .context("physical port attachment index overflow")?;
    let mut names = vec![format!("{path}[{index}]")];
    if port.bits.len() == 1 {
        names.push(path);
    }
    Ok(names)
}

pub(super) fn check(
    inputs: &NativeInventoryInputs<'_>,
    endpoints: &[Endpoint<'_>],
    attachments: &Attachments,
) -> Result<()> {
    let clauses = inputs
        .constraints
        .obligations
        .iter()
        .filter(|clause| clause.property == ConstraintProperty::PhysicalPort)
        .collect::<Vec<_>>();
    if clauses.is_empty() {
        return Ok(());
    }
    let design = &inputs.root.design;
    let modules = design
        .instances
        .iter()
        .map(|instance| {
            (
                instance.path.clone(),
                &design.modules[&instance.module_type],
            )
        })
        .collect::<BTreeMap<_, _>>();
    let mut pins = BTreeMap::new();
    for (index, endpoint) in endpoints.iter().enumerate() {
        let bit = &endpoint.bit;
        let port = &modules[&bit.instance].ports[&bit.port];
        for selector in selectors(&bit.instance, &bit.port, port, bit.ordinal)? {
            ensure!(
                pins.insert(selector, index).is_none(),
                "duplicate physical pin selector"
            );
        }
    }

    let mut top_selectors = BTreeMap::new();
    let mut top_owners = BTreeMap::new();
    if clauses.iter().any(|clause| clause.kind == ObjectKind::Port) {
        let mut bits = endpoints.iter().map(|e| e.bit.clone()).collect::<Vec<_>>();
        let root = HierarchyPath::default();
        for (name, port) in &design.modules[&design.top].ports {
            for ordinal in 0..port.bits.len() {
                for selector in selectors(&root, name, port, ordinal)? {
                    ensure!(
                        top_selectors.insert(selector, bits.len()).is_none(),
                        "duplicate top-level physical port selector"
                    );
                }
                bits.push(PortBit {
                    instance: root.clone(),
                    port: name.clone(),
                    ordinal,
                });
            }
        }
        // Partition once, so many top-level pins do not induce a quadratic
        // scan. Cable terminals are incidence peers, never electronic owners.
        for group in attachments.partition(&bits)? {
            let owners = group
                .iter()
                .copied()
                .filter(|i| *i < endpoints.len() && !endpoints[*i].cable)
                .collect::<Vec<_>>();
            if let [owner] = owners.as_slice() {
                for bit in group.into_iter().filter(|i| *i >= endpoints.len()) {
                    top_owners.insert(bit, *owner);
                }
            }
        }
    }
    for clause in clauses {
        ensure!(
            !clause.is_default && !clause.origins.is_empty(),
            "physical port binding must be an authored clause"
        );
        let ConstraintValue::Text(terminal) = &clause.value else {
            bail!("physical port binding requires a terminal ID");
        };
        let index = match clause.kind {
            ObjectKind::Pin => pins
                .get(&clause.target)
                .context("physical port binding requires one known scalar or indexed pin")?,
            ObjectKind::Port => {
                let bit = top_selectors.get(&clause.target).context(
                    "physical port binding requires one known scalar or indexed top-level port",
                )?;
                top_owners
                    .get(bit)
                    .context("top-level physical port requires exactly one electronic owner")?
            }
            _ => bail!("physical port binding requires a pin or top-level port"),
        };
        ensure!(
            endpoints[*index].terminal.id == *terminal,
            "physical port binding {} disagrees with captured fixed terminal {}",
            clause.target,
            endpoints[*index].terminal.id
        );
    }
    Ok(())
}
