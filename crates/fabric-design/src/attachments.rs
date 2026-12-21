//! Independent scoped attachment reconstruction, without model or producer net IDs.
use crate::{
    identity::HierarchyPath,
    ir::Bit,
    root::{RootLimits, StructuralRoot},
};
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};

/// Ordered bit position within an exact instance port, never a physical lane number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortBit {
    pub instance: HierarchyPath,
    pub port: String,
    pub ordinal: usize,
}
// Scope ordinals are private local interning, derived from exact typed paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ScopedWire {
    scope: usize,
    wire: u64,
}
/// Independently derived connectivity only; this is not a model refinement witness.
#[derive(Debug)]
pub struct Attachments {
    ports: BTreeMap<HierarchyPath, BTreeMap<String, Vec<ScopedWire>>>,
    classes: BTreeMap<ScopedWire, usize>,
}
impl Attachments {
    pub fn from_root(root: &StructuralRoot) -> Result<Self> {
        Self::from_root_with_limits(root, RootLimits::default())
    }
    /// As `from_root`, admitting the root under caller-selected (for example
    /// project-budgeted) limits.
    pub fn from_root_with_limits(root: &StructuralRoot, limits: RootLimits) -> Result<Self> {
        root.validate_with_limits(limits)?;
        let design = &root.design;
        let mut modules =
            BTreeMap::from([(HierarchyPath::default(), &design.modules[&design.top])]);
        for instance in &design.instances {
            modules.insert(
                instance.path.clone(),
                &design.modules[&instance.module_type],
            );
        }
        let scopes: BTreeMap<_, _> = modules
            .keys()
            .enumerate()
            .map(|(i, path)| (path.clone(), i))
            .collect();
        let mut ports = BTreeMap::new();
        let mut adjacency: BTreeMap<ScopedWire, BTreeSet<ScopedWire>> = BTreeMap::new();
        let wire = |scope: usize, bit: Bit| -> Result<ScopedWire> {
            match bit {
                Bit::Wire(wire) => Ok(ScopedWire { scope, wire }),
                Bit::Constant(_) => bail!("unsupported constant physical attachment"),
            }
        };
        for (path, module) in &modules {
            let scope = scopes[path];
            let mut named_ports = BTreeMap::new();
            for (name, port) in &module.ports {
                let mut bits = Vec::with_capacity(port.bits.len());
                for bit in port.bits.iter() {
                    let bit = wire(scope, bit)?;
                    adjacency.entry(bit).or_default();
                    bits.push(bit);
                }
                named_ports.insert(name.clone(), bits);
            }
            ports.insert(path.clone(), named_ports);
        }
        // Only ordered HDL attachment vectors determine cross-scope incidence.
        // Offset/upto are display/index metadata and do not reorder these vectors.
        for instance in &design.instances {
            let child = modules[&instance.path];
            let parent = modules[&instance.parent];
            let cell = &parent.cells[&instance.local_name];
            for (name, shape) in &child.ports {
                let Some(parent_bits) = cell.connections.get(name).filter(|bits| !bits.is_empty())
                else {
                    continue;
                };
                // StructuralRoot already established exact widths and module ownership.
                for (child_bit, parent_bit) in shape.bits.iter().zip(parent_bits.iter()) {
                    let child_bit = wire(scopes[&instance.path], child_bit)?;
                    let parent_bit = wire(scopes[&instance.parent], parent_bit)?;
                    adjacency.entry(child_bit).or_default().insert(parent_bit);
                    adjacency.entry(parent_bit).or_default().insert(child_bit);
                }
            }
        }
        // Traverse actual adjacency; never consume producer union-find representatives.
        let mut classes = BTreeMap::new();
        for start in adjacency.keys() {
            if classes.contains_key(start) {
                continue;
            }
            let class = classes.len();
            let mut pending = vec![*start];
            while let Some(current) = pending.pop() {
                if classes.contains_key(&current) {
                    continue;
                }
                classes.insert(current, class);
                pending.extend(
                    adjacency[&current]
                        .iter()
                        .copied()
                        .filter(|n| !classes.contains_key(n)),
                );
            }
        }
        Ok(Self { ports, classes })
    }
    fn wire(&self, port: &PortBit) -> Result<ScopedWire> {
        self.ports
            .get(&port.instance)
            .with_context(|| format!("unknown attachment instance {}", port.instance.canonical()))?
            .get(&port.port)
            .with_context(|| format!("unknown attachment port {}", port.port))?
            .get(port.ordinal)
            .copied()
            .context("attachment bit ordinal outside declared port")
    }
    pub fn connected(&self, left: &PortBit, right: &PortBit) -> Result<bool> {
        let left = self.wire(left)?;
        let right = self.wire(right)?;
        Ok(self.classes[&left] == self.classes[&right])
    }
    /// Partition caller-supplied endpoints by independently reconstructed incidence.
    /// Members are input ordinals; no producer net identifier crosses this boundary.
    pub fn partition(&self, ports: &[PortBit]) -> Result<Vec<Vec<usize>>> {
        let mut groups = BTreeMap::<usize, Vec<usize>>::new();
        for (index, port) in ports.iter().enumerate() {
            groups
                .entry(self.classes[&self.wire(port)?])
                .or_default()
                .push(index);
        }
        Ok(groups.into_values().collect())
    }
}
