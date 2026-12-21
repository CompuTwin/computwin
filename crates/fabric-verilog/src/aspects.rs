//! Dependence analysis and aspect keys (RT-ARCH-814 step 3).
//!
//! The six aspects of a design (inventory, interface, internal, cabling, connectivity,
//! structure) each read some body items of a module. A parameter is *structural* for an aspect of
//! a module when an item that aspect reads depends on it ([`Item::deps`]), directly, through an
//! enclosing family or choice, or because it is bound into a child parameter that is structural
//! for what the aspect reads of that child. One bottom-up pass over the module graph computes
//! `S(m, a)`; an [`AspectKey`] is the term restricted to `S(m, a)` plus the keys of the children
//! the aspect reads, interned in an [`AspectTable`]. Two terms with the same key share that
//! aspect's result, known from the source and never by comparing results.
//!
//! The analysis is syntactic and over-approximates: an item that reads a parameter through an
//! opaque function depends on it. That can only lose sharing, never invent it.
//!
//! What each aspect reads (the content that two terms with one key must agree on, after
//! expansion):
//!
//! | Aspect | Reads of the module | Reads of each child it names |
//! |---|---|---|
//! | `inventory` | `Place` items and the families and choices around them; for a leaf part, all its parameters | inventory |
//! | `interface` | port ranges and `rt_spec` | none |
//! | `internal` | `Place` items whose child is an internal part (by the bound specification's kind), every `Alias`, port ranges | inventory, internal, interface |
//! | `cabling` | `Place` items whose child is a cable, every `Alias`, port ranges | inventory, cabling, interface |
//! | `connectivity` | every `Place` connection, every `Alias`, port ranges | interface |
//! | `structure` | everything: every parameter | structure |
//!
//! Two points go beyond the one-line table of the design. `Alias` items are read by `internal`,
//! `cabling` and `connectivity` because a net partition restricted to some pins is decided by the
//! unions an `assign` makes. And `internal` and `cabling` read a child's inventory too, because a
//! part's identity (its module, parameters and specification, for example a cable's length) is
//! part of the cell.
use crate::native::TermDesign;
use crate::terms::*;
use anyhow::{Context, Result};
use fabric_design::{
    ir::{ElaboratedDesign, Module},
    specification::ComponentKind,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The kind of an `rt_spec`, from the specification registry; `None` when it is not registered.
pub type SpecKinds<'a> = &'a dyn Fn(&str) -> Option<ComponentKind>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Aspect {
    Inventory,
    Interface,
    Internal,
    Cabling,
    Connectivity,
    Structure,
}

impl Aspect {
    pub const ALL: [Aspect; 6] = [
        Aspect::Inventory,
        Aspect::Interface,
        Aspect::Internal,
        Aspect::Cabling,
        Aspect::Connectivity,
        Aspect::Structure,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Aspect::Inventory => "inventory",
            Aspect::Interface => "interface",
            Aspect::Internal => "internal",
            Aspect::Cabling => "cabling",
            Aspect::Connectivity => "connectivity",
            Aspect::Structure => "structure",
        }
    }
    pub fn index(self) -> usize {
        self as usize
    }
    /// The aspects of a child this aspect reads, in the order they appear in a key.
    pub fn child_reads(self) -> &'static [Aspect] {
        match self {
            Aspect::Inventory => &[Aspect::Inventory],
            Aspect::Interface => &[],
            Aspect::Internal => &[Aspect::Inventory, Aspect::Internal, Aspect::Interface],
            Aspect::Cabling => &[Aspect::Inventory, Aspect::Cabling, Aspect::Interface],
            Aspect::Connectivity => &[Aspect::Interface],
            Aspect::Structure => &[Aspect::Structure],
        }
    }
    /// Whether this aspect reads a placement whose child has this reach.
    pub fn reads_placement(self, reach: Reach) -> bool {
        match self {
            Aspect::Internal => reach.internal,
            Aspect::Cabling => reach.cabling,
            Aspect::Inventory | Aspect::Connectivity | Aspect::Structure => true,
            Aspect::Interface => false,
        }
    }
}

/// Which of the part-selecting aspects read a placement of a child.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reach {
    pub internal: bool,
    pub cabling: bool,
}
impl Reach {
    fn or(self, other: Reach) -> Reach {
        Reach {
            internal: self.internal || other.internal,
            cabling: self.cabling || other.cabling,
        }
    }
}

/// A cable is cabling. A facility scope, an assembly, a panel, a rack or a link request is
/// neither. Every other kind (components, internal and service links, computers, boards,
/// packages) is an internal part.
pub fn classify(kind: ComponentKind) -> Reach {
    use ComponentKind as K;
    match kind {
        K::Cable => Reach {
            internal: false,
            cabling: true,
        },
        K::Panel
        | K::Datacenter
        | K::Floor
        | K::Hall
        | K::Row
        | K::TopologyScope
        | K::Plane
        | K::Tray
        | K::Rack
        | K::RackEquipment
        | K::Assembly
        | K::LinkRequest => Reach::default(),
        _ => Reach {
            internal: true,
            cabling: false,
        },
    }
}

/// The reach of a child with this `rt_spec`: none without one, both when the specification is not
/// in the registry (the kind is unknown, so either aspect may read it).
pub fn reach_of_spec(spec: Option<&str>, kinds: SpecKinds) -> Reach {
    match spec {
        None => Reach::default(),
        Some(spec) => match kinds(spec.trim_end()) {
            Some(kind) => classify(kind),
            None => Reach {
                internal: true,
                cabling: true,
            },
        },
    }
}

/// `S(m, a)` for the six aspects of one module.
pub type ParamSets = [BTreeSet<Name>; 6];

/// The structural parameters of every module reachable, by parsed module name.
#[derive(Debug, Default)]
pub struct Structural {
    pub by_module: HashMap<Name, ParamSets>,
}

impl Structural {
    /// One bottom-up pass. `reach` is the reach of each module as a child (the union over its
    /// terms), so a placement is read by `internal` when some term of its child is an internal
    /// part.
    pub fn compute(defs: &[&ModuleDef], reach: &HashMap<Name, Reach>) -> Structural {
        let by_name: HashMap<&str, &ModuleDef> = defs.iter().map(|d| (&*d.name, *d)).collect();
        let mut out = Structural::default();
        for def in defs {
            out.visit(def, &by_name, reach, &mut Vec::new());
        }
        out
    }

    fn visit(
        &mut self,
        def: &ModuleDef,
        by_name: &HashMap<&str, &ModuleDef>,
        reach: &HashMap<Name, Reach>,
        active: &mut Vec<Name>,
    ) {
        if self.by_module.contains_key(&def.name) || active.contains(&def.name) {
            return;
        }
        active.push(def.name.clone());
        let mut children = BTreeSet::new();
        collect_children(&def.body, &mut children);
        for child in children {
            if let Some(c) = by_name.get(&*child) {
                self.visit(c, by_name, reach, active);
            }
        }
        active.pop();
        let sets = self.of_module(def, reach);
        self.by_module.insert(def.name.clone(), sets);
    }

    fn of_module(&self, def: &ModuleDef, reach: &HashMap<Name, Reach>) -> ParamSets {
        let params: BTreeSet<Name> = def.params.iter().map(|p| p.name.clone()).collect();
        let mut walk = Walk {
            params: &params,
            resolver: def.resolver(true),
            structural: self,
            reach,
            out: Default::default(),
        };
        if !def.blackbox {
            walk.items(&def.body, &BTreeSet::new());
        }
        let mut out = walk.out;
        // the interface: port ranges and the specification expression
        let mut iface = BTreeSet::new();
        for p in &def.ports {
            let mut reads = BTreeSet::new();
            if let Some(r) = &p.ty.range {
                expr_reads(&r.msb, &mut reads);
                expr_reads(&r.lsb, &mut reads);
            }
            iface.extend(walk_deps(&walk.resolver, &params, &reads));
        }
        for a in def.attrs.iter().filter(|a| &*a.name == "rt_spec") {
            if let Some(e) = &a.value {
                let mut reads = BTreeSet::new();
                expr_reads(e, &mut reads);
                iface.extend(walk_deps(&walk.resolver, &params, &reads));
            }
        }
        for a in [Aspect::Internal, Aspect::Cabling, Aspect::Connectivity] {
            out[a.index()].extend(iface.iter().cloned());
        }
        out[Aspect::Interface.index()] = iface;
        // a leaf part's parameters are its identity
        if def.blackbox {
            out[Aspect::Inventory.index()] = params.clone();
        }
        out[Aspect::Structure.index()] = params;
        out
    }
}

fn collect_children(items: &[Item], out: &mut BTreeSet<Name>) {
    for item in items {
        match &item.kind {
            ItemKind::Place(p) => {
                out.insert(p.module.clone());
            }
            ItemKind::Family { block, .. } => collect_children(&block.items, out),
            ItemKind::Choice {
                then, otherwise, ..
            } => {
                collect_children(&then.items, out);
                if let Some(o) = otherwise {
                    collect_children(&o.items, out);
                }
            }
            ItemKind::Case { arms, .. } => arms
                .iter()
                .for_each(|(_, b)| collect_children(&b.items, out)),
            _ => {}
        }
    }
}

fn walk_deps(
    resolver: &Resolver,
    params: &BTreeSet<Name>,
    reads: &BTreeSet<Name>,
) -> BTreeSet<Name> {
    resolver
        .resolve(reads)
        .into_iter()
        .filter(|n| params.contains(n))
        .collect()
}

struct Walk<'a> {
    params: &'a BTreeSet<Name>,
    resolver: Resolver,
    structural: &'a Structural,
    reach: &'a HashMap<Name, Reach>,
    out: ParamSets,
}

impl Walk<'_> {
    fn deps(&self, reads: &BTreeSet<Name>) -> BTreeSet<Name> {
        walk_deps(&self.resolver, self.params, reads)
    }

    fn items(&mut self, items: &[Item], enclosing: &BTreeSet<Name>) {
        for item in items {
            match &item.kind {
                ItemKind::Place(p) => self.place(p, enclosing),
                ItemKind::Alias { .. } => {
                    let deps = self.deps(&item.reads);
                    for a in [Aspect::Internal, Aspect::Cabling, Aspect::Connectivity] {
                        self.out[a.index()].extend(enclosing.iter().cloned());
                        self.out[a.index()].extend(deps.iter().cloned());
                    }
                }
                ItemKind::Family { block, .. } => {
                    let inner = self.enclose(enclosing, item);
                    self.items(&block.items, &inner);
                }
                ItemKind::Choice {
                    then, otherwise, ..
                } => {
                    let inner = self.enclose(enclosing, item);
                    self.items(&then.items, &inner);
                    if let Some(o) = otherwise {
                        self.items(&o.items, &inner);
                    }
                }
                ItemKind::Case { arms, .. } => {
                    let inner = self.enclose(enclosing, item);
                    for (_, b) in arms {
                        self.items(&b.items, &inner);
                    }
                }
                ItemKind::Local { .. } | ItemKind::Wire(_) | ItemKind::Genvar(_) => {}
            }
        }
    }

    /// The enclosing dependences inside a family (its bounds, the genvar itself dropped), choice
    /// or case (its condition).
    fn enclose(&self, enclosing: &BTreeSet<Name>, item: &Item) -> BTreeSet<Name> {
        let mut inner = enclosing.clone();
        inner.extend(self.deps(&item.reads));
        inner
    }

    fn place(&mut self, p: &Place, enclosing: &BTreeSet<Name>) {
        let mut conn = BTreeSet::new();
        for (_, e) in &p.conns {
            if let Some(e) = e {
                let mut reads = BTreeSet::new();
                expr_reads(e, &mut reads);
                conn.extend(self.deps(&reads));
            }
        }
        let bindings: Vec<(&Name, BTreeSet<Name>)> = p
            .bindings
            .iter()
            .map(|(q, e)| {
                let mut reads = BTreeSet::new();
                expr_reads(e, &mut reads);
                (q, self.deps(&reads))
            })
            .collect();
        let child = self.structural.by_module.get(&p.module);
        let reach = self.reach.get(&p.module).copied().unwrap_or(Reach {
            internal: child.is_none(),
            cabling: child.is_none(),
        });
        for a in [
            Aspect::Inventory,
            Aspect::Internal,
            Aspect::Cabling,
            Aspect::Connectivity,
        ] {
            if !a.reads_placement(reach) {
                continue;
            }
            let out = &mut self.out[a.index()];
            out.extend(enclosing.iter().cloned());
            if a != Aspect::Inventory {
                out.extend(conn.iter().cloned());
            }
            match child {
                // a module nothing defines (a dead branch's) is read whole
                None => bindings
                    .iter()
                    .for_each(|(_, d)| out.extend(d.iter().cloned())),
                Some(sets) => {
                    for (q, d) in &bindings {
                        if a.child_reads().iter().any(|c| sets[c.index()].contains(*q)) {
                            out.extend(d.iter().cloned());
                        }
                    }
                }
            }
        }
    }
}

// ---- keys ---------------------------------------------------------------------------------------

/// An interned aspect key: two terms with the same id share that aspect's result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AspectId(pub u32);

/// One child entry of a key: for the inventory a child key with its multiplicity, for the other
/// aspects a cell by local name with the keys of the child aspects the aspect reads.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ChildEntry {
    pub cell: Option<String>,
    pub count: u64,
    pub keys: Vec<AspectId>,
}

/// The term restricted to the structural parameters of one aspect, with the child keys it reads.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AspectKey {
    pub aspect: Aspect,
    /// The parsed module (not the derived one).
    pub module: Name,
    /// Structural parameters with their effective values.
    pub params: Vec<(Name, String)>,
    pub children: Vec<ChildEntry>,
}

/// Interned aspect keys of every term of a design.
#[derive(Debug)]
pub struct AspectTable {
    keys: Vec<AspectKey>,
    ids: HashMap<AspectKey, AspectId>,
    /// Per derived module (term), its key of each aspect.
    of: BTreeMap<TermId, [AspectId; 6]>,
    pub structural: Structural,
    /// The terms of each parsed module.
    pub terms_of_module: BTreeMap<Name, Vec<TermId>>,
}

/// One aspect's numbers: terms, distinct keys, and terms per key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sharing {
    pub terms: usize,
    pub classes: usize,
}
impl Sharing {
    pub fn ratio(&self) -> f64 {
        self.terms as f64 / self.classes.max(1) as f64
    }
}

impl AspectTable {
    /// Keys for a native elaboration that kept its terms.
    pub fn from_design(design: &ElaboratedDesign, kinds: SpecKinds) -> Result<Self> {
        let terms = design
            .terms
            .as_ref()
            .and_then(|t| t.get::<TermDesign>())
            .context("the design has no terms (only the native front end records them)")?;
        Self::build(&design.modules, terms, kinds)
    }

    pub fn build(
        modules: &BTreeMap<String, Module>,
        terms: &TermDesign,
        kinds: SpecKinds,
    ) -> Result<Self> {
        let spec_of = |name: &str| -> Option<&str> {
            modules
                .get(name)
                .and_then(|m| m.attributes.get("rt_spec"))
                .and_then(|v| v.as_str())
        };
        // the reach of each parsed module as a child
        let mut reach: HashMap<Name, Reach> = HashMap::new();
        let mut defs: BTreeMap<Name, &ModuleDef> = BTreeMap::new();
        let mut terms_of_module: BTreeMap<Name, Vec<TermId>> = BTreeMap::new();
        for (name, term) in &terms.term_of {
            let def = terms.def_of(*term);
            defs.insert(def.name.clone(), def);
            terms_of_module
                .entry(def.name.clone())
                .or_default()
                .push(*term);
            let r = reach_of_spec(spec_of(name), kinds);
            let e = reach.entry(def.name.clone()).or_default();
            *e = e.or(r);
        }
        let def_list: Vec<&ModuleDef> = defs.values().copied().collect();
        let structural = Structural::compute(&def_list, &reach);
        let mut table = AspectTable {
            keys: Vec::new(),
            ids: HashMap::new(),
            of: BTreeMap::new(),
            structural,
            terms_of_module,
        };
        let mut done: HashMap<String, [AspectId; 6]> = HashMap::new();
        for name in terms.term_of.keys() {
            table.key_module(name, modules, terms, kinds, &mut done)?;
        }
        for (name, ids) in done {
            table.of.insert(terms.term_of[&name], ids);
        }
        Ok(table)
    }

    fn intern(&mut self, key: AspectKey) -> AspectId {
        if let Some(id) = self.ids.get(&key) {
            return *id;
        }
        let id = AspectId(self.keys.len() as u32);
        self.ids.insert(key.clone(), id);
        self.keys.push(key);
        id
    }

    fn key_module(
        &mut self,
        name: &str,
        modules: &BTreeMap<String, Module>,
        terms: &TermDesign,
        kinds: SpecKinds,
        done: &mut HashMap<String, [AspectId; 6]>,
    ) -> Result<[AspectId; 6]> {
        if let Some(ids) = done.get(name) {
            return Ok(*ids);
        }
        let module = modules
            .get(name)
            .with_context(|| format!("derived module {name} is not in the design"))?;
        let def = terms.def_of(terms.term_of[name]);
        // children first
        let mut cells: Vec<(&String, [AspectId; 6], Reach)> = Vec::new();
        for (cell, c) in &module.cells {
            let ids = self.key_module(&c.module_type, modules, terms, kinds, done)?;
            let spec = modules
                .get(&c.module_type)
                .and_then(|m| m.attributes.get("rt_spec"))
                .and_then(|v| v.as_str());
            cells.push((cell, ids, reach_of_spec(spec, kinds)));
        }
        let sets = self.structural.by_module[&def.name].clone();
        let mut ids = [AspectId(0); 6];
        for a in Aspect::ALL {
            let params: Vec<(Name, String)> = sets[a.index()]
                .iter()
                .filter_map(|p| {
                    module
                        .parameter_default_values
                        .get(&**p)
                        .map(|v| (p.clone(), v.to_string()))
                })
                .collect();
            let children = match a {
                Aspect::Interface => Vec::new(),
                Aspect::Inventory => {
                    let mut counts: BTreeMap<AspectId, u64> = BTreeMap::new();
                    for (_, c, _) in &cells {
                        *counts.entry(c[Aspect::Inventory.index()]).or_insert(0) += 1;
                    }
                    counts
                        .into_iter()
                        .map(|(k, count)| ChildEntry {
                            cell: None,
                            count,
                            keys: vec![k],
                        })
                        .collect()
                }
                _ => cells
                    .iter()
                    .filter(|(_, _, reach)| a.reads_placement(*reach))
                    .map(|(cell, c, _)| ChildEntry {
                        cell: Some((*cell).clone()),
                        count: 1,
                        keys: a.child_reads().iter().map(|r| c[r.index()]).collect(),
                    })
                    .collect(),
            };
            ids[a.index()] = self.intern(AspectKey {
                aspect: a,
                module: def.name.clone(),
                params,
                children,
            });
        }
        done.insert(name.to_owned(), ids);
        Ok(ids)
    }

    pub fn key(&self, id: AspectId) -> &AspectKey {
        &self.keys[id.0 as usize]
    }
    pub fn id_of(&self, aspect: Aspect, term: TermId) -> AspectId {
        self.of[&term][aspect.index()]
    }
    pub fn terms(&self) -> impl Iterator<Item = TermId> + '_ {
        self.of.keys().copied()
    }

    /// The terms of each key of one aspect.
    pub fn classes(&self, aspect: Aspect) -> BTreeMap<AspectId, Vec<TermId>> {
        let mut m: BTreeMap<AspectId, Vec<TermId>> = BTreeMap::new();
        for (term, ids) in &self.of {
            m.entry(ids[aspect.index()]).or_default().push(*term);
        }
        m
    }

    pub fn sharing(&self, aspect: Aspect) -> Sharing {
        Sharing {
            terms: self.of.len(),
            classes: self.classes(aspect).len(),
        }
    }

    /// `S(module, aspect)`.
    pub fn structural_params(&self, module: &str, aspect: Aspect) -> Option<&BTreeSet<Name>> {
        self.structural
            .by_module
            .iter()
            .find(|(n, _)| &***n == module)
            .map(|(_, s)| &s[aspect.index()])
    }

    /// One `aspects` stage-timing line per aspect: terms, classes, sharing ratio.
    pub fn report(&self) {
        for a in Aspect::ALL {
            let s = self.sharing(a);
            fabric_model::stage_timing::mark(&format!(
                "aspects {} terms={} classes={} sharing={:.2}",
                a.name(),
                s.terms,
                s.classes,
                s.ratio()
            ));
        }
    }
}

/// The kind of each specification the project's files declare. A file that does not load
/// contributes nothing, so its specifications read as unknown (and are read by every aspect).
pub fn project_spec_kinds(project: &crate::project::Project) -> BTreeMap<String, ComponentKind> {
    let mut kinds = BTreeMap::new();
    for file in &project.manifest.specifications {
        let Ok(path) = crate::project::declared_path(&project.root, file, true) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        if let Ok(registry) = fabric_design::specification::SpecificationRegistry::from_json(&text)
        {
            for (id, component) in registry.components {
                kinds.entry(id).or_insert(component.kind);
            }
        }
    }
    kinds
}

/// With `COMPUTWIN_STAGE_TIMING` set, key the native design's terms and print one `aspects` line
/// per aspect. Does nothing otherwise, so a build pays no cost.
pub fn report_stage_timing(
    project: &crate::project::Project,
    modules: &BTreeMap<String, Module>,
    terms: &TermDesign,
) {
    if !std::env::var_os("COMPUTWIN_STAGE_TIMING").is_some_and(|v| v != "0") {
        return;
    }
    let kinds = project_spec_kinds(project);
    match AspectTable::build(modules, terms, &|s: &str| kinds.get(s).copied()) {
        Ok(table) => table.report(),
        Err(e) => fabric_model::stage_timing::mark(&format!("aspects failed {e:#}")),
    }
}
