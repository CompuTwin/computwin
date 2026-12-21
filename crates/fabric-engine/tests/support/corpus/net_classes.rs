#![allow(dead_code)]
//! RT-ARCH-814 slice 1a: the per-type net classes expand to the exact bit-partition equivalence
//! relation over all elaborated port and cell-connection bits.
//!
//! Uses a local union-find (`LocalNets`) over `fabric_verilog` types alone, with zero dependency
//! on flat compilation. For every design the check requires:
//! the bundle builder equals the per-bit builder (`law`), the local union-find expansion and the
//! direct instance-by-instance bit union-find produce identical node numbering, identical
//! representatives and identical node/net counts, two bits share a representative if and only if
//! `NetClasses::global_net` assigns them the same `(birth_placement, class, offset)`, and the
//! closed-form `summary().flat_nets` count (computed without expanding) equals the flat net count.
use crate::corpus_checks::{elaborate_yosys, first_choices};
use anyhow::{bail, ensure, Context, Result};
use fabric_verilog::{
    elaborate::{Bit, ElaboratedDesign},
    identity::HierarchyPath,
    net_classes::{
        per_bit::{PerBit, TypeNets},
        NetClass, NetClasses, StepError,
    },
    project::Project,
};
use std::collections::{BTreeMap, HashMap, HashSet};

const NO_NODE: usize = usize::MAX;

/// Local union-find over `(HierarchyPath, wire_id)` bits, used solely by this analytical law.
#[derive(Default)]
pub struct LocalNets {
    parent: Vec<usize>,
    ids: HashMap<HierarchyPath, HashMap<u64, usize>>,
}

impl LocalNets {
    pub fn from_classes(classes: &NetClasses, design: &ElaboratedDesign) -> Result<Self> {
        let classes = classes.expand();
        let mut nets = Self::default();
        let top = &classes.types[&classes.top];
        let mut slots = vec![NO_NODE; top.wires.len()];
        let mut next = 0;
        nets.expand_scope(
            &classes,
            top,
            &HierarchyPath::default(),
            &mut slots,
            design,
            &mut next,
        )?;
        ensure!(
            next == design.instances.len(),
            "missing cell binding for {}",
            design.instances[next].path.canonical()
        );
        Ok(nets)
    }

    fn expand_scope(
        &mut self,
        classes: &PerBit,
        scope: &TypeNets,
        path: &HierarchyPath,
        slots: &mut [usize],
        design: &ElaboratedDesign,
        next: &mut usize,
    ) -> Result<()> {
        for cell in &scope.cells {
            let instance = design
                .instances
                .get(*next)
                .filter(|i| {
                    i.parent == *path
                        && i.local_name == cell.name
                        && i.module_type == cell.module_type
                })
                .context("missing cell binding")?;
            *next += 1;
            let child = &classes.types[&cell.module_type];
            let mut child_slots = vec![NO_NODE; child.wires.len()];
            for &(c, p) in &cell.steps {
                let a = self.node(&mut child_slots, c);
                let b = self.node(slots, p);
                self.join(a, b);
            }
            match &cell.error {
                None => {}
                Some(StepError::WrongWidth(name)) => {
                    bail!("wrong-width binding {}/{name}", instance.path.canonical())
                }
                Some(StepError::ConstantChild) => {
                    bail!(
                        "constant on a physical attachment at {}",
                        instance.path.canonical()
                    )
                }
                Some(StepError::ConstantParent) => {
                    bail!(
                        "constant on a physical attachment at {}",
                        instance.parent.canonical()
                    )
                }
            }
            self.expand_scope(
                classes,
                child,
                &instance.path,
                &mut child_slots,
                design,
                next,
            )?;
        }
        if slots.iter().any(|slot| *slot != NO_NODE) {
            let wires = scope
                .wires
                .iter()
                .zip(slots.iter())
                .filter(|(_, slot)| **slot != NO_NODE)
                .map(|(wire, slot)| (*wire, *slot))
                .collect();
            self.ids.insert(path.clone(), wires);
        }
        Ok(())
    }

    fn node(&mut self, slots: &mut [usize], index: u32) -> usize {
        let slot = &mut slots[index as usize];
        if *slot == NO_NODE {
            *slot = self.parent.len();
            self.parent.push(*slot);
        }
        *slot
    }

    pub fn node_count(&self) -> usize {
        self.parent.len()
    }

    pub fn net_count(&self) -> usize {
        self.parent
            .iter()
            .enumerate()
            .filter(|(id, parent)| id == *parent)
            .count()
    }

    pub fn bit(&mut self, path: &HierarchyPath, bit: &Bit) -> Result<usize> {
        let Bit::Wire(bit) = bit else {
            bail!("constant on a physical attachment at {}", path.canonical());
        };
        if let Some(wires) = self.ids.get_mut(path) {
            if let Some(id) = wires.get(bit) {
                return Ok(*id);
            }
            let id = self.parent.len();
            self.parent.push(id);
            wires.insert(*bit, id);
            return Ok(id);
        }
        let id = self.parent.len();
        self.parent.push(id);
        self.ids.insert(path.clone(), HashMap::from([(*bit, id)]));
        Ok(id)
    }

    pub fn root(&mut self, id: usize) -> usize {
        if self.parent[id] != id {
            self.parent[id] = self.root(self.parent[id]);
        }
        self.parent[id]
    }

    pub fn join(&mut self, a: usize, b: usize) {
        let a = self.root(a);
        let b = self.root(b);
        if a != b {
            self.parent[b] = a;
        }
    }
}

/// Direct global union-find over every instance port bit.
pub fn oracle(design: &ElaboratedDesign) -> Result<LocalNets> {
    let mut nets = LocalNets::default();
    let root = HierarchyPath::default();
    let mut modules = BTreeMap::from([(&root, &design.modules[&design.top])]);
    for instance in &design.instances {
        let module = &design.modules[&instance.module_type];
        let parent = modules
            .get(&instance.parent)
            .context("missing elaborated parent")?;
        let cell = parent
            .cells
            .get(&instance.local_name)
            .context("missing cell binding")?;
        for (name, port) in &module.ports {
            let Some(parent_bits) = cell.connections.get(name).filter(|bits| !bits.is_empty())
            else {
                continue;
            };
            ensure!(
                parent_bits.len() == port.bits.len(),
                "wrong-width binding {}/{name}",
                instance.path.canonical()
            );
            for (child, parent_bit) in port.bits.iter().zip(parent_bits.iter()) {
                let a = nets.bit(&instance.path, &child)?;
                let b = nets.bit(&instance.parent, &parent_bit)?;
                nets.join(a, b);
            }
        }
        modules.insert(&instance.path, module);
    }
    Ok(nets)
}

/// Explicit exclusions for designs that cannot elaborate in a plain first-choice run.
pub const EXCLUDED: &[(&str, &str)] = &[];

struct Check<'a> {
    design: &'a ElaboratedDesign,
    classes: &'a NetClasses,
    old: LocalNets,
    new: LocalNets,
    forward: HashMap<usize, (u32, u64, u64)>,
    keys: HashSet<(u32, u64, u64)>,
    next: usize,
    bits: u64,
}

impl Check<'_> {
    fn scope(
        &mut self,
        type_name: &str,
        path: &HierarchyPath,
        born: &mut Vec<u32>,
        cells: &mut Vec<usize>,
    ) -> Result<(), String> {
        let module = &self.design.modules[type_name];
        let mut bits: Vec<Bit> = Vec::new();
        for port in module.ports.values() {
            bits.extend(port.bits.iter());
        }
        for cell in module.cells.values() {
            bits.extend(cell.connections.values().flat_map(|b| b.iter()));
        }
        for bit in bits {
            let Bit::Wire(wire) = bit else { continue };
            let a = self.old.bit(path, &bit).map_err(|e| format!("{e:#}"))?;
            let b = self.new.bit(path, &bit).map_err(|e| format!("{e:#}"))?;
            if a != b {
                return Err(format!(
                    "{}: wire {wire} id {a} against {b}",
                    path.canonical()
                ));
            }
            let (ra, rb) = (self.old.root(a), self.new.root(b));
            if ra != rb {
                return Err(format!(
                    "{}: wire {wire} representative {ra} against {rb}",
                    path.canonical()
                ));
            }
            let net = self
                .classes
                .global_net(cells, wire)
                .map_err(|e| format!("{e:#}"))?;
            let (class, offset) = match net.class {
                NetClass::Class(c, o) => (u64::from(c), o),
                NetClass::Isolated(w) => ((1 << 63) | w, 0),
            };
            let key = (born[net.placement.len()], class, offset);
            if let Some(previous) = self.forward.insert(ra, key) {
                if previous != key {
                    return Err(format!(
                        "{}: wire {wire} shares representative {ra} with a bit of another net",
                        path.canonical()
                    ));
                }
            }
            self.keys.insert(key);
            self.bits += 1;
        }
        let scope = &self.classes.types[type_name];
        for (index, cell) in scope.cells.iter().enumerate() {
            let instance = &self.design.instances[self.next];
            self.next += 1;
            born.push(self.next as u32);
            cells.push(index);
            self.scope(&cell.module_type, &instance.path, born, cells)?;
            cells.pop();
            born.pop();
        }
        Ok(())
    }
}

pub type Compared = (usize, usize, u64, bool);

pub fn classes_of(design: &ElaboratedDesign) -> Result<NetClasses, String> {
    NetClasses::build(&design.top, &design.modules).map_err(|e| format!("{e:#}"))
}

pub fn compare_design(design: &ElaboratedDesign) -> Result<Compared, String> {
    compare_with(design, &classes_of(design), &|design, classes| {
        LocalNets::from_classes(classes, design)
    })
}

pub fn law(design: &ElaboratedDesign, classes: &Result<NetClasses, String>) -> Result<(), String> {
    let per_bit = NetClasses::build_per_bit(&design.top, &design.modules);
    let classes = match (classes, per_bit) {
        (Ok(classes), Ok(per_bit)) => (classes, per_bit),
        (Err(a), Err(b)) => {
            return if *a == format!("{b:#}") {
                Ok(())
            } else {
                Err(format!("build errors differ: {a} against {b:#}"))
            };
        }
        (Ok(_), Err(e)) => return Err(format!("only the per-bit builder fails: {e:#}")),
        (Err(e), Ok(_)) => return Err(format!("only the bundle builder fails: {e}")),
    };
    let (classes, per_bit) = classes;
    let expanded = classes.expand();
    if expanded.types.keys().ne(per_bit.types.keys()) {
        return Err("the expansion and the per-bit form have different types".into());
    }
    for (name, a) in &expanded.types {
        let b = &per_bit.types[name];
        if a.wires != b.wires {
            return Err(format!("{name}: wires differ"));
        }
        if a.classes != b.classes || a.class_of != b.class_of {
            return Err(format!(
                "{name}: the class of a wire differs ({} classes against {})",
                a.classes, b.classes
            ));
        }
        if a.touched != b.touched {
            return Err(format!("{name}: touched differs"));
        }
        for (index, (x, y)) in a.cells.iter().zip(&b.cells).enumerate() {
            if x != y {
                return Err(format!(
                    "{name}: cell {index} ({}) differs: steps {} against {}, pins {} against {}, new nets {} against {}, error {:?} against {:?}",
                    x.name,
                    x.steps.len(),
                    y.steps.len(),
                    x.pins.len(),
                    y.pins.len(),
                    x.new_nets,
                    y.new_nets,
                    x.error,
                    y.error
                ));
            }
        }
        if a.cells.len() != b.cells.len() {
            return Err(format!("{name}: cell counts differ"));
        }
    }
    if expanded != per_bit {
        return Err("the expansion differs from the per-bit form".into());
    }
    let (summary, old) = (classes.summary(), per_bit.summary());
    if summary.module_types != old.module_types
        || summary.net_classes != old.net_classes
        || summary.bit_work != old.unique_net_work as u64
        || summary.flat_nets != old.flat_nets
    {
        return Err(format!("summaries differ: {summary:?} against {old:?}"));
    }
    Ok(())
}

pub fn compare_with(
    design: &ElaboratedDesign,
    classes: &Result<NetClasses, String>,
    build: &dyn Fn(&ElaboratedDesign, &NetClasses) -> Result<LocalNets>,
) -> Result<Compared, String> {
    law(design, classes)?;
    let new = match classes {
        Ok(classes) => build(design, classes),
        Err(error) => Err(anyhow::anyhow!("{error}")),
    };
    let (old, new) = match (oracle(design), new) {
        (Ok(old), Ok(new)) => (old, new),
        (Err(a), Err(b)) => {
            if format!("{a:#}") != format!("{b:#}") {
                return Err(format!("errors differ: {a:#} against {b:#}"));
            }
            return Ok((design.instances.len(), 0, 0, false));
        }
        (Ok(_), Err(e)) => return Err(format!("only the new nets fail: {e:#}")),
        (Err(e), Ok(_)) => return Err(format!("only the oracle fails: {e:#}")),
    };
    if old.node_count() != new.node_count() {
        return Err(format!(
            "node counts {} against {}",
            old.node_count(),
            new.node_count()
        ));
    }
    let classes = classes.as_ref().map_err(Clone::clone)?;
    let flat = old.net_count();
    let summary = classes.summary();
    if summary.flat_nets != flat as u128 || new.net_count() != flat {
        return Err(format!(
            "summary counts {} flat nets, the oracle has {flat}, the expansion {}",
            summary.flat_nets,
            new.net_count()
        ));
    }
    let mut check = Check {
        design,
        classes,
        old,
        new,
        forward: HashMap::new(),
        keys: HashSet::new(),
        next: 0,
        bits: 0,
    };
    check.scope(
        &design.top,
        &HierarchyPath::default(),
        &mut vec![0],
        &mut vec![],
    )?;
    if check.next != design.instances.len() {
        return Err("instances left over".into());
    }
    if check.old.node_count() != check.new.node_count() {
        return Err("node counts differ after the queries".into());
    }
    if check.keys.len() != check.forward.len() {
        return Err(format!(
            "the partitions differ: {} nets by representative, {} by placement and class",
            check.forward.len(),
            check.keys.len()
        ));
    }
    Ok((design.instances.len(), flat, check.bits, true))
}

pub fn check(
    design: &ElaboratedDesign,
    classes: &Result<NetClasses, String>,
) -> Result<String, String> {
    let (instances, nets, bits, built) = compare_with(design, classes, &|design, classes| {
        LocalNets::from_classes(classes, design)
    })?;
    Ok(format!(
        "instances={instances} nets={nets} bits={bits} nets_built={built}"
    ))
}

pub fn run(design: &str) -> Result<String, String> {
    let input = crate::corpus_checks::minimal::design_path(design);
    let project = Project::load(&input.design).map_err(|e| format!("load: {e:#}"))?;
    let (elaborated, _) = elaborate_yosys(&project, &first_choices(&project));
    let elaborated = elaborated.map_err(|e| format!("elaborate: {e:#}"))?;
    check(&elaborated, &classes_of(&elaborated))
}
