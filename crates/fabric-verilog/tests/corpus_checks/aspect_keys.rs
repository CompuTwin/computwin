//! RT-ARCH-814 step 3: dependence analysis and aspect keys.
//!
//! Soundness is checked by brute force: for every design, terms with equal aspect keys must have
//! equal aspect content after expansion, where the content is computed here from the elaborated
//! modules alone (cells, pins, the net partition) and shares nothing with the analysis except the
//! definition of which part kinds an aspect reads.
use fabric_design::{
    ir::{Bit, Bits, Module, ModuleDeclaration},
    specification::{ComponentKind, SpecificationRegistry},
};
use fabric_verilog::{
    aspects::{reach_of_spec, Aspect, AspectTable, Reach},
    block_tree::BlockTree,
    elaborate::{ElaboratedDesign, Frontend, Limits},
    native::{item_at, TermDesign},
    project::{declared_path, Project},
    terms::{ItemKind, TermId},
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Designs the analysis cannot be checked on in this plain run, with the reason. A listed design
/// must keep failing to check and an unlisted one must check, so neither a regression nor a quiet
/// fix goes unnoticed.
pub const EXCLUDED: &[(&str, &str)] = &[];

/// Designs the native reader hands to Yosys as a whole (no terms exist for them), with the
/// construct. The RISC-V designs instantiate `rt_riscv_bank bank` beside a wire `bank`.
pub use super::native_frontend::FALLBACK;

pub type Kinds = BTreeMap<String, ComponentKind>;

/// The modules, declarations, terms and specification kinds one check reads.
pub trait Subject {
    fn modules(&self) -> &BTreeMap<String, Module>;
    fn declarations(&self) -> &BTreeMap<String, ModuleDeclaration>;
    fn terms(&self) -> &TermDesign;
    fn kinds(&self) -> &Kinds;
}

impl<S: Subject> Subject for Box<S> {
    fn modules(&self) -> &BTreeMap<String, Module> {
        (**self).modules()
    }
    fn declarations(&self) -> &BTreeMap<String, ModuleDeclaration> {
        (**self).declarations()
    }
    fn terms(&self) -> &TermDesign {
        (**self).terms()
    }
    fn kinds(&self) -> &Kinds {
        (**self).kinds()
    }
}

/// A native elaboration through the elaborator: its modules and declarations, the terms it
/// carries, and the kinds of the project's specifications.
pub struct Elaborated<'a> {
    pub design: &'a ElaboratedDesign,
    pub terms: &'a TermDesign,
    pub kinds: &'a Kinds,
}

impl<'a> Elaborated<'a> {
    /// `None` when the design carries no terms (only the native front end records them).
    pub fn new(design: &'a ElaboratedDesign, kinds: &'a Kinds) -> Option<Self> {
        let terms = design.terms.as_ref()?.get::<TermDesign>()?;
        Some(Self {
            design,
            terms,
            kinds,
        })
    }
}

impl Subject for Elaborated<'_> {
    fn modules(&self) -> &BTreeMap<String, Module> {
        &self.design.modules
    }
    fn declarations(&self) -> &BTreeMap<String, ModuleDeclaration> {
        &self.design.declarations
    }
    fn terms(&self) -> &TermDesign {
        self.terms
    }
    fn kinds(&self) -> &Kinds {
        self.kinds
    }
}

/// The kind of every specification the project's registry holds.
pub fn registry_kinds(project: &Project) -> Result<Kinds, String> {
    let mut kinds = Kinds::new();
    for file in &project.manifest.specifications {
        let path = declared_path(&project.root, file, true).map_err(|e| format!("{e:#}"))?;
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let registry = SpecificationRegistry::from_json(&text)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        for (id, component) in registry.components {
            kinds.entry(id).or_insert(component.kind);
        }
    }
    Ok(kinds)
}

pub fn table_of(loaded: &impl Subject) -> AspectTable {
    let kinds = loaded.kinds();
    let started = std::time::Instant::now();
    let table = AspectTable::build(loaded.modules(), loaded.terms(), &|s: &str| {
        kinds.get(s).copied()
    })
    .unwrap();
    eprintln!(
        "aspect_keys keyed {} terms in {:.1} ms",
        loaded.terms().term_of.len(),
        started.elapsed().as_secs_f64() * 1e3
    );
    table
}

// ---- the brute-force content of an aspect -------------------------------------------------------

/// The content of each aspect of a derived module, computed from the elaborated modules alone and
/// interned, so equal ids are equal contents however deep they nest.
pub struct Oracle<'a> {
    modules: &'a BTreeMap<String, Module>,
    kinds: &'a Kinds,
    interner: HashMap<String, u32>,
    memo: HashMap<(Aspect, String), u32>,
    leaves: HashMap<String, BTreeMap<String, u64>>,
}

impl<'a> Oracle<'a> {
    pub fn new(modules: &'a BTreeMap<String, Module>, kinds: &'a Kinds) -> Self {
        Self {
            modules,
            kinds,
            interner: HashMap::new(),
            memo: HashMap::new(),
            leaves: HashMap::new(),
        }
    }

    fn intern(&mut self, value: Value) -> u32 {
        let next = self.interner.len() as u32;
        *self.interner.entry(value.to_string()).or_insert(next)
    }

    fn spec(&self, name: &str) -> Option<&'a str> {
        self.modules[name]
            .attributes
            .get("rt_spec")
            .and_then(Value::as_str)
    }

    fn reach(&self, name: &str) -> Reach {
        let kinds = self.kinds;
        reach_of_spec(self.spec(name), &|s: &str| kinds.get(s).copied())
    }

    /// Multiset of leaf parts (module, effective parameters, specification) after expansion.
    fn leaves(&mut self, name: &str) -> BTreeMap<String, u64> {
        if let Some(m) = self.leaves.get(name) {
            return m.clone();
        }
        let module = &self.modules[name];
        let mut out: BTreeMap<String, u64> = BTreeMap::new();
        if module.attributes.contains_key("blackbox") {
            let key = format!(
                "{}|{}|{}",
                module.original_name(name),
                json!(module.parameter_default_values),
                module
                    .attributes
                    .get("rt_spec")
                    .and_then(Value::as_str)
                    .unwrap_or("")
            );
            out.insert(key, 1);
        } else {
            for cell in module.cells.values() {
                for (k, n) in self.leaves(&cell.module_type) {
                    *out.entry(k).or_insert(0) += n;
                }
            }
        }
        self.leaves.insert(name.to_owned(), out.clone());
        out
    }

    /// The net partition over the module's ports and the pins of the cells `keep` admits, with
    /// classes numbered by first appearance.
    fn pins(&self, name: &str, keep: &dyn Fn(&str) -> bool) -> Vec<Value> {
        let module = &self.modules[name];
        let mut classes: HashMap<u64, usize> = HashMap::new();
        let mut bits = |bits: &Bits| -> Value {
            Value::Array(
                bits.iter()
                    .map(|b| match b {
                        Bit::Constant(c) => json!(format!("c{c}")),
                        Bit::Wire(w) => {
                            let next = classes.len();
                            json!(*classes.entry(w).or_insert(next))
                        }
                    })
                    .collect(),
            )
        };
        let mut out = Vec::new();
        for (p, port) in &module.ports {
            out.push(json!(["port", p, bits(&port.bits)]));
        }
        for (c, cell) in &module.cells {
            if keep(&cell.module_type) {
                for (p, b) in &cell.connections {
                    out.push(json!(["pin", c, p, bits(b)]));
                }
            }
        }
        out
    }

    pub fn content(&mut self, aspect: Aspect, name: &str) -> u32 {
        if let Some(id) = self.memo.get(&(aspect, name.to_owned())) {
            return *id;
        }
        let module = &self.modules[name];
        let value = match aspect {
            Aspect::Interface => json!({
                "spec": self.spec(name),
                "ports": module.ports.iter().map(|(n, p)| {
                    (n.clone(), json!([p.direction, p.bits.len(), p.offset, p.upto]))
                }).collect::<BTreeMap<_, _>>(),
            }),
            Aspect::Inventory => json!(self.leaves(name)),
            Aspect::Internal | Aspect::Cabling => {
                let wants = |a: Aspect, reach: Reach| a.reads_placement(reach);
                let mut cells = Vec::new();
                for (cell, c) in &module.cells {
                    if wants(aspect, self.reach(&c.module_type)) {
                        let child = c.module_type.clone();
                        cells.push(json!([
                            cell,
                            self.content(Aspect::Inventory, &child),
                            self.content(aspect, &child),
                            self.content(Aspect::Interface, &child),
                        ]));
                    }
                }
                let reach_of = |t: &str| self.reach(t);
                let pins = self.pins(name, &|t| wants(aspect, reach_of(t)));
                json!({"cells": cells, "pins": pins, "iface": self.content(Aspect::Interface, name)})
            }
            Aspect::Connectivity => {
                let mut cells = Vec::new();
                for (cell, c) in &module.cells {
                    let child = c.module_type.clone();
                    cells.push(json!([cell, self.content(Aspect::Interface, &child)]));
                }
                let pins = self.pins(name, &|_| true);
                json!({"cells": cells, "pins": pins, "iface": self.content(Aspect::Interface, name)})
            }
            Aspect::Structure => {
                let mut classes: HashMap<u64, usize> = HashMap::new();
                let mut bits = |bits: &Bits| -> Value {
                    Value::Array(
                        bits.iter()
                            .map(|b| match b {
                                Bit::Constant(c) => json!(format!("c{c}")),
                                Bit::Wire(w) => {
                                    let next = classes.len();
                                    json!(*classes.entry(w).or_insert(next))
                                }
                            })
                            .collect(),
                    )
                };
                let ports: Vec<Value> = module
                    .ports
                    .iter()
                    .map(|(n, p)| json!([n, p.direction, p.offset, p.upto, bits(&p.bits)]))
                    .collect();
                let mut cell_rows = Vec::new();
                for (cell, c) in &module.cells {
                    let conns: Vec<Value> = c
                        .connections
                        .iter()
                        .map(|(p, b)| json!([p, bits(b)]))
                        .collect();
                    cell_rows.push((cell.clone(), c.module_type.clone(), c, conns));
                }
                let nets: Vec<Value> = module
                    .netnames
                    .iter()
                    .map(|(n, w)| {
                        json!([n, bits(&w.bits), w.attributes, w.offset, w.upto, w.signed])
                    })
                    .collect();
                let mut attributes = module.attributes.clone();
                attributes.remove("top");
                let cells: Vec<Value> = cell_rows
                    .into_iter()
                    .map(|(cell, ty, c, conns)| {
                        json!([
                            cell,
                            self.content(Aspect::Structure, &ty),
                            c.attributes,
                            conns
                        ])
                    })
                    .collect();
                json!({
                    "attributes": attributes,
                    "parameters": module.parameter_default_values,
                    "ports": ports, "cells": cells, "nets": nets,
                })
            }
        };
        let id = self.intern(value);
        self.memo.insert((aspect, name.to_owned()), id);
        id
    }
}

/// What a sweep of one design found.
#[derive(Debug, Default)]
pub struct Checked {
    pub terms: usize,
    /// Groups of two or more terms with one key that were compared, over all aspects.
    pub groups: usize,
    /// Per aspect: terms and classes.
    pub sharing: Vec<(Aspect, usize, usize)>,
}

/// Group terms by aspect key and require equal contents within a group.
pub fn soundness(loaded: &impl Subject, table: &AspectTable) -> Result<Checked, String> {
    let mut oracle = Oracle::new(loaded.modules(), loaded.kinds());
    let mut checked = Checked {
        terms: loaded.terms().term_of.len(),
        ..Default::default()
    };
    for aspect in Aspect::ALL {
        let classes = table.classes(aspect);
        checked
            .sharing
            .push((aspect, table.sharing(aspect).terms, classes.len()));
        for members in classes.values().filter(|m| m.len() > 1) {
            checked.groups += 1;
            let names: Vec<&String> = members.iter().map(|t| &loaded.terms().name_of[t]).collect();
            let first = oracle.content(aspect, names[0]);
            for other in &names[1..] {
                if oracle.content(aspect, other) != first {
                    return Err(format!(
                        "{} key is shared by {} and {} but their contents differ",
                        aspect.name(),
                        names[0],
                        other
                    ));
                }
            }
        }
    }
    Ok(checked)
}

/// `BlockTree` placement counts equal the `Children` multiplicities, and the provenance of every
/// cell and union names the body item that made it.
pub fn terms_agree_with_the_tree(loaded: &impl Subject) -> Result<(), String> {
    let limits = Limits::default();
    let top = &loaded.terms().name_of[&loaded.terms().top];
    let tree = BlockTree::build(
        top,
        loaded.modules(),
        loaded.declarations(),
        limits.max_unique_work,
        limits.max_depth,
    )
    .map_err(|e| format!("block tree: {e:#}"))?;
    terms_agree_with(loaded, &tree)
}

/// The same check against a block tree the caller already built from these modules.
pub fn terms_agree_with(loaded: &impl Subject, tree: &BlockTree) -> Result<(), String> {
    let t = loaded.terms();
    if tree.types.len() != t.term_of.len() {
        return Err(format!(
            "{} block types but {} terms",
            tree.types.len(),
            t.term_of.len()
        ));
    }
    // cells of each type per child type against Children multiplicities
    let mut placements: BTreeMap<TermId, u128> = BTreeMap::new();
    placements.insert(t.top, 1);
    for (name, ty) in &tree.types {
        let term = *t
            .term_of
            .get(name)
            .ok_or_else(|| format!("{name} has no term"))?;
        let mut counted: BTreeMap<TermId, u64> = BTreeMap::new();
        for cell in &ty.cells {
            *counted.entry(t.term_of[&cell.module_type]).or_insert(0) += 1;
        }
        if counted != t.children[&term].by_term() {
            return Err(format!("{name}: block tree cells differ from Children"));
        }
        if t.children[&term].total() as usize != ty.cells.len() {
            return Err(format!("{name}: Children total differs from cells"));
        }
    }
    // total placements, summed from the top by Children alone, equal the tree's
    let mut order: Vec<TermId> = Vec::new();
    fn visit(t: &TermDesign, term: TermId, seen: &mut BTreeSet<TermId>, out: &mut Vec<TermId>) {
        if !seen.insert(term) {
            return;
        }
        for child in t.children[&term].by_term().keys() {
            visit(t, *child, seen, out);
        }
        out.push(term);
    }
    visit(t, t.top, &mut BTreeSet::new(), &mut order);
    for term in order.iter().rev() {
        let here = placements.get(term).copied().unwrap_or(0);
        for (child, n) in t.children[term].by_term() {
            *placements.entry(child).or_insert(0) += here * u128::from(n);
        }
    }
    for (name, ty) in &tree.types {
        if placements[&t.term_of[name]] != ty.placements {
            return Err(format!(
                "{name}: placements {} by Children, {} by the tree",
                placements[&t.term_of[name]], ty.placements
            ));
        }
    }
    // provenance
    for (name, module) in loaded.modules() {
        let term = t.term_of[name];
        let def = t.def_of(term);
        let prov = &t.provenance[name];
        if prov.cells.keys().ne(module.cells.keys()) {
            return Err(format!("{name}: provenance cells differ from the module"));
        }
        for (cell, path) in &prov.cells {
            let item = item_at(&def.body, path)
                .ok_or_else(|| format!("{name}/{cell}: path {path:?} leaves the body"))?;
            let ItemKind::Place(p) = &item.kind else {
                return Err(format!("{name}/{cell}: path {path:?} is not a placement"));
            };
            if !cell.ends_with(&*p.name) {
                return Err(format!("{name}/{cell}: item places `{}`", p.name));
            }
        }
        for u in &prov.unions {
            let item = item_at(&def.body, &u.path)
                .ok_or_else(|| format!("{name}: union path {:?} leaves the body", u.path))?;
            if !matches!(item.kind, ItemKind::Alias { .. }) {
                return Err(format!("{name}: union path {:?} is not an alias", u.path));
            }
        }
        if prov.ports.keys().ne(module.ports.keys()) {
            return Err(format!("{name}: provenance ports differ from the module"));
        }
    }
    Ok(())
}
/// Check a native elaboration of one design: the terms agree with the block tree built from the
/// same modules (the caller's `tree`), and equal aspect keys have equal content. A design the
/// reader handed to Yosys has no terms; it must be in the `FALLBACK` list for the construct that
/// put it outside the subset, and a listed one must elaborate natively.
pub fn check(
    design: &str,
    fallback: &[(&str, &str)],
    kinds: &Result<Kinds, String>,
    native: &super::native_frontend::Native,
    tree: Option<&Result<BlockTree, String>>,
) -> Result<String, String> {
    let listed = fallback.iter().find(|(n, _)| *n == design);
    let elaborated = match native {
        Err(e) => return Err(format!("native front end fails: {e:#}")),
        Ok(Err(reason)) => {
            return match listed {
                Some((_, construct)) if reason.contains(construct) => {
                    Ok("fallback (no terms)".into())
                }
                Some((_, construct)) => {
                    Err(format!("falls back for `{reason}`, not for `{construct}`"))
                }
                None => Err(format!("falls back ({reason}) but is not listed")),
            };
        }
        Ok(Ok(elaborated)) => elaborated,
    };
    if let Some((_, construct)) = listed {
        return Err(format!(
            "is listed as a fallback ({construct}) but elaborates natively"
        ));
    }
    let kinds = kinds.as_ref().map_err(Clone::clone)?;
    let subject = Elaborated::new(elaborated, kinds)
        .ok_or_else(|| "the native elaboration carries no terms".to_owned())?;
    let tree = tree
        .expect("the native block tree is built when the reader elaborates")
        .as_ref()
        .map_err(Clone::clone)?;
    terms_agree_with(&subject, tree)?;
    let table = table_of(&subject);
    let c = soundness(&subject, &table)?;
    let sharing: Vec<String> = c
        .sharing
        .iter()
        .map(|(a, t, k)| format!("{}={t}/{k}", a.name()))
        .collect();
    Ok(format!(
        "sound terms={} groups={} {}",
        c.terms,
        c.groups,
        sharing.join(" ")
    ))
}

/// One design on its own.
pub fn run(design: &str, fallback: &[(&str, &str)]) -> Result<String, String> {
    let input = super::minimal::design_path(design);
    let project = Project::load(&input.design).map_err(|e| format!("load: {e:#}"))?;
    let limits = super::elaborator(&project, Frontend::Native).limits;
    let native = super::native_frontend::elaborate_native(&project);
    let tree = match &native {
        Ok(Ok(d)) => Some(super::build_tree(&limits, d)),
        _ => None,
    };
    check(
        design,
        fallback,
        &registry_kinds(&project),
        &native,
        tree.as_ref(),
    )
}
