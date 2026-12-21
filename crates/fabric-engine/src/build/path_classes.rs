//! `PathClasses` (RT-ARCH-814 step 4b.5c): the optical path classes of the design from the paths
//! the term fold closes.
//!
//! Every closed path of [`super::paths::Paths`] is an interned [`LinkSig`]: its two device ends and
//! the cable and passive steps between them, as types and terminals. This module reads the facts
//! the flat route walk reads (the specification of each part, the cable's length, the connector of
//! each cable, the lane at each end, the connector faces of a passive part) from the type rows, and
//! calls the flat code for the rest: the polarity trace and the assessment of a class
//! (`verilog_optical::{polarity_of, assess}`). A class is one [`OwnedClass`] key; the links are
//! counted over the placements of the terms that close them, never listed.
use super::ids::LocalCell;
use super::internal::LocalPin;
use super::passive_requirements::path_modes::{
    cable_candidates_for_mates, cable_candidates_for_passive_segment, choose_passive_path_modes,
    PassiveCableClassSig, PassivePathClassKey, TerminalModeSig,
};
#[cfg(test)]
use super::paths::closed_flat_oriented_from_stored;
use super::paths::{closed_flat_oriented, shared_closed_flat, FlatLink, StepSig};
use super::routes::{CableTypeRow, CableTypes, FaceRow, Faces, ModelSource, PassiveRow};
use super::wiring::{
    lane_path, render_terminal, terms_along, PanelMap, PanelMapOf, Pinned, Step, Structure,
    WireSource,
};
use super::BuildCx;
use crate::model_store::StoredModel;
use crate::verilog_optical::{self as optical, EndKey, HopFacts, StepKey, Tally};
use anyhow::{bail, Context, Result};
use fabric_model::{
    connector_geometry::ConnectorSpec,
    normalized::{Table, TermKey},
    optical::{ConstraintMode, OpticalBudgets, PolarityState, StepKind},
    CableMedium,
};
use fabric_verilog::identity::escape;
use fabric_verilog::specification::{BoundSpecification, ComponentSpecification};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct OwnedEnd {
    pub specification: String,
    pub mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct OwnedStep {
    pub kind: StepKind,
    pub specification: String,
    pub length_nm: Option<u64>,
    pub front: String,
    pub back: String,
}

/// The class of a link, owned: the same ordering as the flat borrowed key.
pub type OwnedKey = (OwnedEnd, OwnedEnd, Vec<OwnedStep>, PolarityState);

/// What classifying one interned link found.
pub struct Classified {
    pub key: OwnedKey,
    /// The link is a fiber link (the flat optical path only visits those).
    pub fiber: bool,
    /// The two orientations disagree whether the lanes are known: the flat verdict then depends on
    /// which end the connection starts from, which is a matter of names.
    pub split: bool,
    /// An end's mode is not decided by types: more than one mode, so the flat build reads the
    /// configured cable.
    pub by_constraint: bool,
    pub walk: Option<fabric_model::optical::PolarityWalk>,
}

#[derive(Clone, Copy)]
enum ClassifierSource<'a, 'b> {
    Build(&'a BuildCx<'b>),
    Stored(&'a StoredModel),
}

/// The type facts a classification reads, loaded once.
pub struct Classifier<'a, 'b> {
    source: ClassifierSource<'a, 'b>,
    bounds: HashMap<TermKey, Arc<BoundSpecification>>,
    cables: HashMap<TermKey, Arc<CableTypeRow>>,
    panels: HashMap<TermKey, Arc<PanelMapOf>>,
    faces: HashMap<TermKey, Arc<Vec<(String, FaceRow)>>>,
    pub profiles: BTreeMap<String, ConnectorSpec>,
    pair_losses: HashMap<String, Option<u64>>,
}

impl<'a, 'b> Classifier<'a, 'b> {
    pub fn new(cx: &'a BuildCx<'b>) -> Result<Self> {
        let mut bounds = HashMap::new();
        let mut cables = HashMap::new();
        let mut panels = HashMap::new();
        let mut faces = HashMap::new();
        for term in cx.ids().keys() {
            if let Some(b) = super::parts::operating_bound(cx, term)? {
                bounds.insert(term, b);
            }
            if let Some(row) = cx.get::<CableTypes>(term)?.as_ref().clone() {
                cables.insert(term, row);
            }
            if let Some(map) = cx.get::<PanelMap>(term)?.as_ref().clone() {
                panels.insert(term, map);
            }
            faces.insert(term, cx.get::<Faces>(term)?);
        }
        let authored = cx.registry().authored_connectors();
        let profiles = fabric_model::authored_connectors::design_connector_catalog(&authored)
            .map_err(|e| anyhow::anyhow!("connector catalog: {e}"))?
            .into_profiles();
        let pair_losses = authored
            .iter()
            .map(|entry| {
                (
                    entry.id.clone(),
                    entry
                        .mated_pair_loss
                        .as_ref()
                        .map(|loss| loss.millidecibels),
                )
            })
            .collect();
        Ok(Self {
            source: ClassifierSource::Build(cx),
            bounds,
            cables,
            panels,
            faces,
            profiles,
            pair_losses,
        })
    }

    /// Construct a classifier from a stored SQLite/normalized model (for `model_store::verify`).
    pub(crate) fn new_stored(stored: &'a StoredModel) -> Result<Self> {
        let model = &stored.model;
        let bindings = &stored.bindings;
        let mut spec_cache: HashMap<String, Arc<BoundSpecification>> = HashMap::new();
        let mut bounds = HashMap::new();
        for &term in model.terms.keys() {
            let mut lookup = term;
            while !bindings.terms.contains_key(&lookup) {
                let Some(base) = model.terms.get(&lookup).and_then(|t| t.variant_of) else {
                    break;
                };
                lookup = base;
            }
            if let Some(id) = bindings.terms.get(&lookup) {
                let bound = if let Some(cached) = spec_cache.get(id) {
                    Arc::clone(cached)
                } else {
                    let b = Arc::new(crate::verilog_persistence::bound_from_tables(
                        &bindings.specifications,
                        &bindings.bindings,
                        id,
                    )?);
                    spec_cache.insert(id.clone(), Arc::clone(&b));
                    b
                };
                bounds.insert(term, bound);
            }
        }
        let mut cables = HashMap::new();
        let mut panels = HashMap::new();
        let mut faces_by_term: HashMap<TermKey, Vec<(String, FaceRow)>> = HashMap::new();
        for (key, row) in &model.rows {
            match key.table {
                Table::CableTypes => {
                    let cable: CableTypeRow = serde_json::from_value(row.clone())?;
                    cables.insert(key.term, Arc::new(cable));
                }
                Table::PassiveMaps => {
                    let passive: PassiveRow = serde_json::from_value(row.clone())?;
                    let map = PanelMapOf::new(
                        passive.front.into_iter().map(LocalPin).collect(),
                        passive.back.into_iter().map(LocalPin).collect(),
                        passive.mapping,
                    );
                    panels.insert(key.term, Arc::new(map));
                }
                Table::Faces => {
                    let face: FaceRow = serde_json::from_value(row.clone())?;
                    faces_by_term
                        .entry(key.term)
                        .or_default()
                        .push((key.key.clone(), face));
                }
                _ => {}
            }
        }
        let mut faces = HashMap::new();
        for (term, mut rows) in faces_by_term {
            rows.sort_by_key(|(_, face)| face.pin);
            faces.insert(term, Arc::new(rows));
        }
        let authored: Vec<_> = match model.root_facts.get("authored_connectors") {
            Some(val) => {
                let mut fabric = fabric_model::FabricDef::default();
                fabric.authored_connectors = serde_json::from_value(val.clone())?;
                fabric.authored_connectors
            }
            None => Vec::new(),
        };
        let profiles = fabric_model::authored_connectors::design_connector_catalog(&authored)
            .map_err(|e| anyhow::anyhow!("connector catalog: {e}"))?
            .into_profiles();
        let pair_losses = authored
            .iter()
            .map(|entry| {
                (
                    entry.id.clone(),
                    entry
                        .mated_pair_loss
                        .as_ref()
                        .map(|loss| loss.millidecibels),
                )
            })
            .collect();
        Ok(Self {
            source: ClassifierSource::Stored(stored),
            bounds,
            cables,
            panels,
            faces,
            profiles,
            pair_losses,
        })
    }

    pub(crate) fn spec(&self, ty: TermKey) -> Option<&ComponentSpecification> {
        self.bounds.get(&ty).map(|b| &b.specification)
    }

    pub(crate) fn bound(&self, ty: TermKey) -> Option<&BoundSpecification> {
        self.bounds.get(&ty).map(Arc::as_ref)
    }

    pub(super) fn end_key(
        &self,
        end: (fabric_model::normalized::TermKey, u32),
    ) -> (OwnedEnd, bool) {
        let unbound = OwnedEnd {
            specification: optical::UNBOUND.to_owned(),
            mode: optical::UNSELECTED_MODE.to_owned(),
        };
        let Some(spec) = self.spec(end.0) else {
            return (unbound, false);
        };
        let Some(terminal) = spec.terminals.get(end.1 as usize) else {
            return (unbound, false);
        };
        match terminal.modes.as_slice() {
            [only] => (
                OwnedEnd {
                    specification: spec.id.clone(),
                    mode: only.clone(),
                },
                false,
            ),
            _ => (
                OwnedEnd {
                    specification: spec.id.clone(),
                    mode: optical::UNSELECTED_MODE.to_owned(),
                },
                terminal.modes.len() > 1,
            ),
        }
    }

    fn ends(
        &self,
        link: &FlatLink,
        modes: Option<(&str, &str)>,
    ) -> (OwnedEnd, bool, OwnedEnd, bool) {
        let (mut from, from_mode) = self.end_key(link.a);
        let (mut to, to_mode) = self.end_key(link.b);
        if let Some((a, b)) = modes {
            if from_mode {
                from.mode = a.to_owned();
            }
            if to_mode {
                to.mode = b.to_owned();
            }
        }
        (from, from_mode, to, to_mode)
    }

    pub(crate) fn single_mode_of(&self, ty: TermKey) -> Option<(String, Option<u64>)> {
        let bound = self.bounds.get(&ty)?;
        let mut all = bound.modes.iter();
        let (Some((name, mode)), None) = (all.next(), all.next()) else {
            return None;
        };
        Some((name.clone(), mode.rate_bps))
    }

    /// Resolve the cable modes along a closed link using the single shared pure solver
    /// (`choose_passive_path_modes`), matching `Flat` (`verilog_constraints::passive_path_choices`).
    pub(crate) fn passive_path_modes(
        &self,
        link: &FlatLink,
        src_first: bool,
    ) -> Result<Vec<(String, Option<u64>)>> {
        self.passive_path_modes_with_clauses(link, src_first, &[], &[])
    }

    pub(crate) fn passive_path_modes_with_clauses(
        &self,
        link: &FlatLink,
        src_first: bool,
        net_clauses: &[super::passive_requirements::path_modes::PassiveNetClause],
        objectives: &[String],
    ) -> Result<Vec<(String, Option<u64>)>> {
        if net_clauses.is_empty() && objectives.is_empty() {
            let single_cables: Option<Vec<(String, Option<u64>)>> = link
                .steps
                .iter()
                .filter(|step| step.cable)
                .map(|step| self.single_mode_of(step.ty))
                .collect();
            if let Some(modes) = single_cables {
                if !modes.is_empty() {
                    return Ok(modes);
                }
            }
        }

        let (start, ordered_steps, end) = if src_first {
            (link.a, link.steps.clone(), link.b)
        } else {
            let rev_steps = link
                .steps
                .iter()
                .rev()
                .map(|s| StepSig {
                    cable: s.cable,
                    ty: s.ty,
                    pin_in: s.pin_out,
                    pin_out: s.pin_in,
                })
                .collect();
            (link.b, rev_steps, link.a)
        };
        let term_sig = |ty: TermKey, pin: u32| -> Option<TerminalModeSig> {
            self.bounds
                .get(&ty)
                .and_then(|b| TerminalModeSig::from_bound(b, pin))
        };
        let start_sig = term_sig(start.0, start.1);
        let end_sig = term_sig(end.0, end.1);
        let cable_count = ordered_steps.iter().filter(|s| s.cable).count();
        if cable_count == 0 {
            bail!("a closed path has no cable");
        }
        let is_single_cable = cable_count == 1;
        let end_sigs: Vec<TerminalModeSig> = [start_sig.clone(), end_sig.clone()]
            .into_iter()
            .flatten()
            .collect();

        let mut cables = Vec::with_capacity(cable_count);
        for (si, step) in ordered_steps.iter().enumerate() {
            if !step.cable {
                continue;
            }
            let Some(bound) = self.bounds.get(&step.ty) else {
                bail!("a closed path has a cable with no specification mode");
            };
            let length_nm = self.cable_length_nm(step.ty);
            let prev_sig = if si == 0 {
                start_sig.clone()
            } else {
                let p = &ordered_steps[si - 1];
                term_sig(p.ty, p.pin_out)
            };
            let next_sig = if si + 1 == ordered_steps.len() {
                end_sig.clone()
            } else {
                let n = &ordered_steps[si + 1];
                term_sig(n.ty, n.pin_in)
            };
            let neighbors: Vec<TerminalModeSig> =
                [prev_sig, next_sig].into_iter().flatten().collect();
            let candidates = if is_single_cable && end_sigs.iter().all(|sig| sig.is_device) {
                cable_candidates_for_mates(bound, length_nm, &neighbors, &end_sigs)
            } else {
                cable_candidates_for_passive_segment(bound, length_nm, &neighbors)
            };
            let length_unknown = length_nm
                .is_none()
                .then(|| format!("cable '{}'", bound.specification.id));
            cables.push(PassiveCableClassSig {
                stock_id: bound.specification.id.clone(),
                length_unknown,
                candidates,
            });
        }
        let ordered_clauses = if src_first {
            net_clauses.to_vec()
        } else {
            net_clauses
                .iter()
                .map(|c| {
                    let mut c2 = c.clone();
                    c2.cable_indices = c
                        .cable_indices
                        .iter()
                        .map(|&idx| cable_count - 1 - idx)
                        .collect();
                    c2
                })
                .collect()
        };
        let key = PassivePathClassKey {
            tie_order: (0..cables.len()).collect(),
            cables,
            net_clauses: ordered_clauses,
            objectives: objectives.to_vec(),
        };
        let sol = choose_passive_path_modes(&key)
            .map_err(|e| anyhow::anyhow!("passive path mode selection failed: {e:?}"))?;
        let mut out: Vec<(String, Option<u64>)> = sol
            .cable_modes
            .into_iter()
            .map(|c| (c.mode, c.rate_bps))
            .collect();
        if !src_first {
            out.reverse();
        }
        Ok(out)
    }

    /// With only domain obligations, selection depends solely on the ordered
    /// physical path types. No placement can request another operating mode.
    pub(super) fn has_only_domain_constraints(&self) -> bool {
        use fabric_verilog::constraints::ObjectKind;
        let ClassifierSource::Build(cx) = self.source else {
            return false;
        };
        cx.scoped().is_some_and(|constraints| {
            constraints
                .root
                .obligations
                .iter()
                .all(|clause| clause.kind == ObjectKind::Domain)
                && constraints
                    .scoped
                    .iter()
                    .all(|clause| clause.obligation.kind == ObjectKind::Domain)
        })
    }

    /// The modes the two ends of a closed path take when the types (and shared passive-path
    /// mode solver) decide the configuration of its cables (`verilog_optical::end_of`): for each
    /// end, the one mode of its terminal that some cable of the link is configured to (by mode
    /// id), `<unselected>` when there is not exactly one; an end with one mode keeps it.
    pub(super) fn configured_end_modes(
        &self,
        link: &FlatLink,
        src_first: bool,
    ) -> Option<(String, String)> {
        let cables: Vec<String> = self
            .passive_path_modes(link, src_first)
            .ok()?
            .into_iter()
            .map(|(mode, _)| mode)
            .collect();
        Some(self.selected_end_modes(link, &cables))
    }

    /// Resolve port mode IDs from the already configured cable mode IDs.
    pub(super) fn selected_end_modes(
        &self,
        link: &FlatLink,
        cables: &[String],
    ) -> (String, String) {
        let end = |end: (fabric_model::normalized::TermKey, u32)| -> String {
            let (spec_end, multi) = self.end_key(end);
            if !multi {
                return spec_end.mode;
            }
            let modes = &self.spec(end.0).expect("a bound end").terminals[end.1 as usize].modes;
            let chosen: Vec<&String> = modes.iter().filter(|m| cables.contains(m)).collect();
            match chosen.as_slice() {
                [only] => (*only).clone(),
                _ => optical::UNSELECTED_MODE.to_owned(),
            }
        };
        (end(link.a), end(link.b))
    }

    /// The two ends of a closed path as the flat optical and latency keys spell them (the mode
    /// of a multi-mode end is chosen by a constraint: `modes`, else unselected).
    pub(super) fn ends_of(
        &self,
        link: &FlatLink,
        modes: Option<(&str, &str)>,
    ) -> (OwnedEnd, OwnedEnd) {
        let (from, _, to, _) = self.ends(link, modes);
        (from, to)
    }

    /// The length a cable type states, in nanometers.
    pub(super) fn cable_length_nm(&self, ty: fabric_model::normalized::TermKey) -> Option<u64> {
        self.cables
            .get(&ty)
            .and_then(|r| r.length_nm)
            .map(|l| l.nm())
    }

    /// The specifications of the design by id.
    pub(super) fn specifications(&self) -> HashMap<&str, &ComponentSpecification> {
        self.bounds
            .values()
            .map(|b| (b.specification.id.as_str(), &b.specification))
            .collect()
    }

    /// Whether the lanes of a route that starts at `end` are named on every face: the start
    /// connector is a lane granular face of a transceiver.
    fn evidenced(&self, end: (fabric_model::normalized::TermKey, u32)) -> bool {
        self.spec(end.0)
            .is_some_and(|spec| optical::endpoint_lane_evidenced(spec, end.1))
    }

    fn cable_row(&self, ty: fabric_model::normalized::TermKey) -> Result<&CableTypeRow> {
        self.cables
            .get(&ty)
            .map(|r| r.as_ref())
            .context("a cable step names a cable type")
    }

    /// The facts of each step along `steps` (from one end to the other).
    fn facts<'s>(&'s self, steps: &[StepSig], evidenced: bool) -> Result<Vec<HopFacts<'s>>> {
        let mut out = Vec::with_capacity(steps.len());
        for (i, step) in steps.iter().enumerate() {
            if step.cable {
                let row = self.cable_row(step.ty)?;
                let lane = |pin: u32| -> Result<u32> {
                    row.ends
                        .iter()
                        .find_map(|e| e.pins.iter().position(|p| *p == pin))
                        .map(|l| l as u32)
                        .context("a cable step names a terminal of its type")
                };
                out.push(HopFacts::Cable {
                    specification: self.spec(step.ty),
                    entry: row
                        .end_connector_of(step.pin_in)
                        .context("a cable step enters by an end of its type")?,
                    exit: row
                        .end_connector_of(step.pin_out)
                        .context("a cable step leaves by an end of its type")?,
                    lane_in: lane(step.pin_in)?,
                    lane_out: lane(step.pin_out)?,
                    lane_evidenced: evidenced,
                });
            } else {
                let map = self
                    .panels
                    .get(&step.ty)
                    .context("a panel step names a panel type")?;
                let forward = map.front.iter().any(|p| p.0 == step.pin_in);
                // The lane of a terminal in its own face (a panel has several faces).
                let face_lane = |pin: u32| -> u32 {
                    self.faces
                        .get(&step.ty)
                        .and_then(|f| f.get(pin as usize))
                        .and_then(|(_, row)| row.lane)
                        .unwrap_or(0)
                };
                let (front_lane, back_lane) = if forward {
                    (face_lane(step.pin_in), face_lane(step.pin_out))
                } else {
                    (face_lane(step.pin_out), face_lane(step.pin_in))
                };
                // The connector of a face is the connector of the cable plugged into it: the
                // step before enters by one face, the step after leaves by the other.
                // The cable before leaves by its `pin_out` end, the cable after enters by its
                // `pin_in` end: each end has its own connector (RT-ARCH-974).
                let connector = |at: Option<usize>, leaving: bool| -> Result<&str> {
                    let at = at.context("a passive part sits between two cables")?;
                    let s = steps
                        .get(at)
                        .context("a passive part sits between two cables")?;
                    if !s.cable {
                        bail!("two passive parts meet without a cable between them");
                    }
                    self.cable_row(s.ty)?
                        .end_connector_of(if leaving { s.pin_out } else { s.pin_in })
                        .context("a cable step names an end of its type")
                };
                let before = connector(i.checked_sub(1), true)?;
                let after = connector(Some(i + 1), false)?;
                let (front, back) = if forward {
                    (before, after)
                } else {
                    (after, before)
                };
                out.push(HopFacts::Panel {
                    specification: self.spec(step.ty),
                    front,
                    back,
                    front_lane,
                    back_lane,
                    forward,
                });
            }
        }
        Ok(out)
    }

    fn step_keys(&self, steps: &[StepSig], facts: &[HopFacts<'_>]) -> Vec<OwnedStep> {
        steps
            .iter()
            .zip(facts)
            .map(|(step, fact)| match fact {
                HopFacts::Cable { .. } => OwnedStep {
                    kind: StepKind::Cable,
                    specification: self
                        .spec(step.ty)
                        .map_or(optical::UNBOUND.to_owned(), |s| s.id.clone()),
                    length_nm: self
                        .cables
                        .get(&step.ty)
                        .and_then(|r| r.length_nm)
                        .map(|l| l.nm()),
                    front: String::new(),
                    back: String::new(),
                },
                HopFacts::Panel { front, back, .. } => OwnedStep {
                    kind: StepKind::Panel,
                    specification: self
                        .spec(step.ty)
                        .map_or(optical::UNBOUND.to_owned(), |s| s.id.clone()),
                    length_nm: None,
                    front: (*front).to_owned(),
                    back: (*back).to_owned(),
                },
            })
            .collect()
    }

    /// Whether the two walking directions of a link disagree whether the lanes are named: the
    /// flat verdict then depends on which end the connection starts from.
    pub fn split(&self, link: &FlatLink) -> Result<bool> {
        let (ab, ba) = self.known(link)?;
        Ok(ab != ba)
    }

    fn known(&self, link: &FlatLink) -> Result<(bool, bool)> {
        let back = link.reversed();
        let facts_ab = self.facts(&link.steps, self.evidenced(link.a))?;
        let facts_ba = self.facts(&back.steps, self.evidenced(link.b))?;
        Ok((self.lane_known(&facts_ab), self.lane_known(&facts_ba)))
    }

    fn lane_known(&self, facts: &[HopFacts<'_>]) -> bool {
        matches!(
            facts.first(),
            Some(HopFacts::Cable { entry, lane_evidenced, .. })
                if *lane_evidenced
                    || self.profiles.get(*entry).is_some_and(|p| p.active_pairs.len() == 1)
        )
    }

    /// Classify one closed path. `src_first`: the connection starts at the end `a` (its lanes are
    /// known from the first step in that direction), else at `b`.
    ///
    /// `modes` are the modes the two ends take when types do not decide them (those of the
    /// configured cables, which only the flat constraint resolution knows): a side input of the
    /// oracle, `None` in production, where such an end stays unselected and is counted.
    pub fn classify(
        &self,
        link: &FlatLink,
        src_first: bool,
        modes: Option<(&str, &str)>,
    ) -> Result<Classified> {
        let steps_ab = &link.steps;
        let back = link.reversed();
        let steps_ba = &back.steps;
        let fiber = steps_ab
            .iter()
            .find(|s| s.cable)
            .and_then(|s| self.cables.get(&s.ty))
            .is_some_and(|r| r.medium == CableMedium::Fiber)
            // The flat route walk does not visit the legs of a harness (they are not cable
            // segments of its connector tables).
            && !steps_ab.iter().any(|s| {
                s.cable && self.cables.get(&s.ty).is_some_and(|r| r.harness.is_some())
            });
        let (from, from_mode, to, to_mode) = self.ends(link, modes);
        let facts_ab = self.facts(steps_ab, self.evidenced(link.a))?;
        let facts_ba = self.facts(steps_ba, self.evidenced(link.b))?;
        let keys_ab = self.step_keys(steps_ab, &facts_ab);
        let keys_ba = self.step_keys(steps_ba, &facts_ba);
        let (known_ab, known_ba) = (self.lane_known(&facts_ab), self.lane_known(&facts_ba));
        let forward = (from.clone(), to.clone(), keys_ab);
        let backward = (to, from, keys_ba);
        let flip = backward < forward;
        let ((from, to, steps), facts) = if flip {
            (backward, facts_ba)
        } else {
            (forward, facts_ab)
        };
        let known = if src_first { known_ab } else { known_ba };
        let (verdict, walk) = optical::polarity_of(&self.profiles, &facts, known);
        let walk = walk.map(|w| optical::with_maps(w, &facts));
        Ok(Classified {
            key: (from, to, steps, verdict),
            fiber,
            split: known_ab != known_ba,
            by_constraint: from_mode || to_mode,
            walk,
        })
    }
}

/// The route rate of a link (RT-ARCH-814 step 4b.5c section 5): what `verilog_bandwidth::route_rate`
/// reads, from the types of the cables along the link. The aggregate checks per constraint scope
/// (the sums and the search over cable mode configurations) are constraint resolution, step 6.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RateKey {
    /// Every cable of the link has exactly one mode and the modes agree: the mode tuple, the
    /// protocol of the first cable's mode and the mode name of each cable, in the order of the
    /// link.
    Mode {
        key: crate::verilog_internal::ModeKey,
        protocol: fabric_verilog::specification::Protocol,
        modes: Vec<String>,
    },
    /// Every cable has one mode but two of them differ: the flat route refuses it
    /// ("aggregate passive path has inconsistent configured modes").
    Inconsistent,
    /// A cable has several compatible modes: the configured one is a constraint result (step 6).
    ByConstraint,
    /// A cable of the link is not bound to a specification, or the link has no cable.
    Unbound,
}

impl Classifier<'_, '_> {
    pub(super) fn has_grouped_cable(&self, link: &FlatLink) -> bool {
        link.steps.iter().filter(|step| step.cable).any(|step| {
            self.bounds.get(&step.ty).is_some_and(|bound| {
                bound.specification.terminals.len() > 2
                    && !crate::verilog_harness::is_harness(bound)
            })
        })
    }

    /// The rate key of a closed path, in either walking direction.
    pub fn rate_key(&self, link: &FlatLink) -> RateKey {
        let mut found: Option<(
            crate::verilog_internal::ModeKey,
            fabric_verilog::specification::Protocol,
        )> = None;
        let mut modes = Vec::new();
        for step in link.steps.iter().filter(|s| s.cable) {
            let Some(bound) = self.bounds.get(&step.ty) else {
                return RateKey::Unbound;
            };
            let mut all = bound.modes.iter();
            let (Some((name, mode)), None) = (all.next(), all.next()) else {
                return if bound.modes.is_empty() {
                    RateKey::Unbound
                } else {
                    RateKey::ByConstraint
                };
            };
            let tuple = crate::verilog_internal::mode_key(mode);
            match &found {
                Some((previous, _)) if *previous != tuple => return RateKey::Inconsistent,
                Some(_) => {}
                None => found = Some((tuple, mode.protocol.clone())),
            }
            modes.push(name.clone());
        }
        match found {
            Some((key, protocol)) => RateKey::Mode {
                key,
                protocol,
                modes,
            },
            None => RateKey::Unbound,
        }
    }
}

/// How the connections of one tuple divide when the flat result depends on more than the
/// tuple's types: which end each starts from (names), and the modes of ends whose mode a
/// constraint chooses. Known only to a caller that can list the connections (the oracle).
#[derive(Debug, Clone)]
pub struct LinkVariant {
    pub count: u128,
    /// The connections start at the end `a` of the tuple (else at `b`).
    pub src_first: bool,
    /// The modes of `a` and `b` when a constraint chooses them.
    pub modes: Option<(String, String)>,
}

/// What only the flat build knows, handed in by tests: how the connections of a tuple divide
/// (`variants`), and the modes the ends of the connection that starts at an absolute path take
/// (`modes_at`: the mode of the source end, then of the destination end).
pub struct SideInput<'r> {
    pub variants: &'r dyn Fn(&FlatLink) -> Option<Vec<LinkVariant>>,
    pub modes_at: &'r dyn Fn(&str) -> Option<(String, String)>,
}

/// What the classification of a build counted.
#[derive(Debug, Default, Clone)]
pub struct ClassStats {
    pub links: u128,
    pub fiber_links: u128,
    pub tuples: usize,
    pub classes: usize,
    pub split_tuples: usize,
    /// Tuples whose verdict or end modes depend on what only the flat build knows and the caller
    /// gave no side input: the class then reads the first end and the unselected mode.
    pub unresolved_split: usize,
    pub by_constraint_tuples: usize,
    /// Classes whose least link the search did not find (the representative link is then empty).
    pub unlocated: usize,
    /// Lane paths the least-end searches materialized, and heap pops.
    pub search_paths: usize,
    pub search_pops: usize,
}

/// The least link of a class by `(source, destination)`.
pub struct Least {
    pub src: String,
    pub dst: String,
    pub walk: Option<fabric_model::optical::PolarityWalk>,
}

/// Pre-resolved per-link / per-cable mode splits from `Step::Bandwidth`, `ModeProof`, or
/// `tg_cable_mode`, applied without listing placements.
#[derive(Debug, Clone, Default)]
pub struct ResolvedLinkModes {
    /// Overrides for specific `(FlatLink, orientation)`: each entry lists `((from_mode, to_mode), count)`
    /// whose counts sum to `<= total_count` for that `(FlatLink, orientation)`. Any remainder uses
    /// `choose_passive_path_modes`.
    pub link_splits: BTreeMap<(FlatLink, Option<bool>), Vec<((String, String), u128)>>,
    /// Per-(scope_term, cable_subchain) configured cable mode name (for `least_link` matching).
    pub cable_overrides: HashMap<(TermKey, Vec<LocalCell>), String>,
    /// Per-anchor-owner `(hops_from_owner, cable_suffix, mode)` configured cable mode name for
    /// partial `Hop` sub-runs (`1 < w < placements_of(term)`).
    pub hop_cable_overrides:
        HashMap<TermKey, Vec<(Vec<super::placement_runs::Hop>, Vec<LocalCell>, String)>>,
    /// Per-(scope_term, device_subchain, pin) configured end mode name (for `least_link` matching).
    pub end_overrides: HashMap<(TermKey, Vec<LocalCell>, u32), String>,
    /// Verified per-cable-type uniform mode from `tg_cable_mode` (when all rows of a multi-mode
    /// type agree on one realized mode via constraints/preferences, for `StoredModel` verification).
    pub type_overrides: HashMap<TermKey, String>,
}

impl ResolvedLinkModes {
    /// Canonical outermost-first lookup across both `cable_overrides` and `hop_cable_overrides`.
    /// `terms` must have length `chain.len() + 1` (from `terms_along(source, owner, chain)`).
    pub(crate) fn override_for(&self, terms: &[TermKey], chain: &[LocalCell]) -> Option<&str> {
        if (self.cable_overrides.is_empty() && self.hop_cable_overrides.is_empty())
            || terms.len() != chain.len() + 1
        {
            return None;
        }
        for k in 0..=chain.len() {
            if let Some(mode) = self.cable_overrides.get(&(terms[k], chain[k..].to_vec())) {
                return Some(mode.as_str());
            }
            if k < chain.len() {
                if let Some(entries) = self.hop_cable_overrides.get(&terms[k]) {
                    let rem_len = chain.len() - k;
                    for (hops, suffix, mode) in entries {
                        if rem_len == hops.len() + suffix.len()
                            && hops.iter().enumerate().all(|(i, h)| {
                                terms[k + i] == h.parent
                                    && h.run.start <= chain[k + i].0
                                    && chain[k + i].0 < h.run.end
                            })
                            && chain[k + hops.len()..] == suffix[..]
                        {
                            return Some(mode.as_str());
                        }
                    }
                }
            }
        }
        None
    }
}

impl Classifier<'_, '_> {
    fn orientation_src_first(&self, link: &FlatLink, orientation: Option<bool>) -> bool {
        match orientation {
            Some(dir) => dir,
            None => match link.steps.as_slice() {
                [only] if only.cable => self
                    .cables
                    .get(&only.ty)
                    .and_then(|row| row.ends.first())
                    .is_some_and(|end| end.pins.contains(&only.pin_in)),
                _ => true,
            },
        }
    }

    fn terminal_label_at<S: WireSource + ?Sized>(
        &self,
        source: &S,
        term: TermKey,
        pin: u32,
    ) -> Result<String> {
        if let Some(spec) = self.spec(term) {
            if let Some(t) = spec.terminals.get(pin as usize) {
                return Ok(t.id.clone());
            }
        }
        source.terminal_id(term, LocalPin(pin))
    }

    pub(super) fn resolve_override_modes<S: WireSource + ?Sized>(
        &self,
        source: &S,
        root: TermKey,
        link: &FlatLink,
        path: &super::wiring::LanePath,
        resolved: Option<&ResolvedLinkModes>,
    ) -> Option<(String, String)> {
        self.resolve_placed_modes(source, root, link, path, resolved, &[], &[])
    }

    pub(super) fn resolve_placed_modes<S: WireSource + ?Sized>(
        &self,
        source: &S,
        root: TermKey,
        link: &FlatLink,
        path: &super::wiring::LanePath,
        resolved: Option<&ResolvedLinkModes>,
        clauses: &[super::passive_requirements::path_modes::PassiveNetClause],
        objectives: &[String],
    ) -> Option<(String, String)> {
        let end_key_a = self.end_key(link.a);
        let end_key_b = self.end_key(link.b);
        if !end_key_a.1 && !end_key_b.1 {
            return None;
        }
        let mut cables: Option<Vec<String>> = None;
        let single_cables: Option<Vec<String>> = link
            .steps
            .iter()
            .filter(|s| s.cable)
            .map(|s| self.single_mode_of(s.ty).map(|(m, _)| m))
            .collect();
        if let Some(modes) = single_cables {
            if !modes.is_empty() {
                cables = Some(modes);
            }
        }
        if cables.is_none() {
            // A compound route selects tied modes from its naturally first
            // exposed terminal, including when a forwarding spoke reads it backwards.
            let src_first = if path.cables().nth(1).is_some() {
                let a = super::wiring::render_terminal(source, root, &path.start).ok()?;
                let b = super::wiring::render_terminal(source, root, &path.end).ok()?;
                fabric_model::path_order::compare_paths(&a, &b).is_lt()
            } else {
                true
            };
            if let Ok(modes) =
                self.passive_path_modes_with_clauses(link, src_first, clauses, objectives)
            {
                cables = Some(modes.into_iter().map(|(m, _)| m).collect());
            }
        }
        let mut cables = cables?;
        if let Some(resolved) = resolved {
            if !resolved.cable_overrides.is_empty() || !resolved.hop_cable_overrides.is_empty() {
                let mut cable_idx = 0usize;
                for step in &path.steps {
                    if let Step::Segment { cable, .. } = step {
                        let terms = terms_along(source, root, cable);
                        if let Some(mode) = resolved.override_for(&terms, cable) {
                            if let Some(slot) = cables.get_mut(cable_idx) {
                                *slot = mode.to_owned();
                            }
                        }
                        cable_idx += 1;
                    }
                }
            }
        }
        let (mut a_mode, mut b_mode) = self.selected_end_modes(link, &cables);
        if let Some(resolved) = resolved {
            if !resolved.end_overrides.is_empty() {
                let find_end = |pinned: &Pinned| -> Option<String> {
                    let terms = terms_along(source, root, &pinned.chain);
                    for k in (0..=pinned.chain.len()).rev() {
                        if let Some(mode) = resolved.end_overrides.get(&(
                            terms[k],
                            pinned.chain[k..].to_vec(),
                            pinned.pin.0,
                        )) {
                            return Some(mode.clone());
                        }
                    }
                    None
                };
                if end_key_a.1 {
                    if let Some(m) = find_end(&path.start) {
                        a_mode = m;
                    }
                }
                if end_key_b.1 {
                    if let Some(m) = find_end(&path.end) {
                        b_mode = m;
                    }
                }
            }
        }
        Some((a_mode, b_mode))
    }

    /// The least `(source, destination)` among the links of a class, found from the term
    /// structure and materialized as one lane path (RT-ARCH-814 step 4b.5c section 3).
    pub fn least_link(
        &self,
        class: &OwnedKey,
        ends: &std::collections::HashSet<(TermKey, u32)>,
        modes_at: Option<&dyn Fn(&str) -> Option<(String, String)>>,
        resolved: Option<&ResolvedLinkModes>,
        counts: &mut (usize, usize),
    ) -> Result<Option<Least>> {
        match self.source {
            ClassifierSource::Build(cx) => {
                self.least_link_with_source(cx, class, ends, modes_at, resolved, counts)
            }
            ClassifierSource::Stored(stored) => {
                let source = ModelSource::new(&stored.model, &stored.model);
                self.least_link_with_source(&source, class, ends, modes_at, resolved, counts)
            }
        }
    }

    fn least_link_with_source<S: WireSource + ?Sized>(
        &self,
        source: &S,
        class: &OwnedKey,
        ends: &std::collections::HashSet<(TermKey, u32)>,
        modes_at: Option<&dyn Fn(&str) -> Option<(String, String)>>,
        resolved: Option<&ResolvedLinkModes>,
        counts: &mut (usize, usize),
    ) -> Result<Option<Least>> {
        use std::cmp::Reverse;
        let root = source.root();
        let mut by_term: HashMap<TermKey, Vec<u32>> = HashMap::new();
        for (term, pin) in ends {
            by_term.entry(*term).or_default().push(*pin);
        }
        for pins in by_term.values_mut() {
            pins.sort_unstable();
        }
        let mut holds: HashMap<TermKey, bool> = HashMap::new();
        fn holds_end<S: WireSource + ?Sized>(
            source: &S,
            term: TermKey,
            by_term: &HashMap<TermKey, Vec<u32>>,
            memo: &mut HashMap<TermKey, bool>,
        ) -> bool {
            if let Some(known) = memo.get(&term) {
                return *known;
            }
            let found = by_term.contains_key(&term)
                || (0..source.cell_count(term)).any(|i| {
                    holds_end(
                        source,
                        source.child(term, LocalCell(i as u32)),
                        by_term,
                        memo,
                    )
                });
            memo.insert(term, found);
            found
        }
        const CELL: u32 = u32::MAX;
        let mut heap: std::collections::BinaryHeap<Reverse<(String, u32, Vec<LocalCell>)>> =
            std::collections::BinaryHeap::new();
        heap.push(Reverse((String::new(), CELL, Vec::new())));
        while let Some(Reverse((key, pin, chain))) = heap.pop() {
            counts.1 += 1;
            let term = source.term_at(root, &chain);
            if pin == CELL {
                let path = key.strip_suffix('/').unwrap_or(&key).to_owned();
                if !chain.is_empty() {
                    for pin in by_term.get(&term).into_iter().flatten() {
                        let id = self.terminal_label_at(source, term, *pin)?;
                        heap.push(Reverse((
                            format!("{path}/{}", escape(&id)),
                            *pin,
                            chain.clone(),
                        )));
                    }
                }
                for index in 0..source.cell_count(term) {
                    let cell = LocalCell(index as u32);
                    if !holds_end(source, source.child(term, cell), &by_term, &mut holds) {
                        continue;
                    }
                    let rendered = source.render_cell(term, cell);
                    let mut next = chain.clone();
                    next.push(cell);
                    heap.push(Reverse((
                        if path.is_empty() {
                            format!("{rendered}/")
                        } else {
                            format!("{path}/{rendered}/")
                        },
                        CELL,
                        next,
                    )));
                }
                continue;
            }
            let start = Pinned {
                chain,
                pin: LocalPin(pin),
            };
            let Some(path) =
                lane_path(source, &start).with_context(|| format!("the lane path from {key}"))?
            else {
                continue;
            };
            counts.0 += 1;
            let link = FlatLink::from_lane(source, root, &path);
            let dst = render_terminal(source, root, &path.end)?;
            let eligible = match link.steps.as_slice() {
                // A direct cable: its source is the end of its first end face.
                [only] if only.cable => self
                    .cables
                    .get(&only.ty)
                    .and_then(|row| row.ends.first())
                    .is_some_and(|end| end.pins.contains(&only.pin_in)),
                // Panel composition visits its possible starts in natural path order.
                _ => fabric_model::path_order::compare_paths(&key, &dst).is_lt(),
            };
            if !eligible {
                continue;
            }
            let modes = modes_at
                .and_then(|f| f(&key))
                .or_else(|| self.resolve_override_modes(source, root, &link, &path, resolved));
            let classified = self.classify(
                &link,
                true,
                modes.as_ref().map(|(a, b)| (a.as_str(), b.as_str())),
            )?;
            if classified.fiber && classified.key == *class {
                return Ok(Some(Least {
                    src: key,
                    dst,
                    walk: classified.walk,
                }));
            }
        }
        Ok(None)
    }
}

/// The optical budgets of the design from the closed paths of the term track: the classes from
/// the interned tuples, the least link of each class by the search of
/// [`Classifier::least_link`]. `side` is the flat build's knowledge, for tests: how the
/// connections of a split tuple divide and the modes a constraint chose.
pub fn optical_budgets(
    cx: &BuildCx<'_>,
    mode: ConstraintMode,
    side: Option<&SideInput<'_>>,
) -> Result<(OpticalBudgets, ClassStats)> {
    optical_budgets_with_orientation(cx, mode, side).map(|(budgets, stats, _)| (budgets, stats))
}

/// Also distinguish an unresolved fiber orientation from an unresolved end mode.
pub(super) fn optical_budgets_with_orientation(
    cx: &BuildCx<'_>,
    mode: ConstraintMode,
    side: Option<&SideInput<'_>>,
) -> Result<(OpticalBudgets, ClassStats, bool)> {
    let classifier = Classifier::new(cx)?;
    let closed_oriented = closed_flat_oriented(cx)?;
    let default_resolved = if side.is_none() && super::bandwidth::has_clauses(cx) {
        Some(super::bandwidth::resolved_link_modes(cx)?)
    } else {
        None
    };
    assess_links(
        &classifier,
        None,
        || Ok(closed_oriented),
        mode,
        side,
        default_resolved.as_ref(),
    )
}

/// Producer entry point reusing already-solved bandwidth/cable mode splits.
pub(crate) fn optical_budgets_with_resolved(
    cx: &BuildCx<'_>,
    mode: ConstraintMode,
    resolved: Option<&ResolvedLinkModes>,
) -> Result<OpticalBudgets> {
    let classifier = Classifier::new(cx)?;
    assess_links(
        &classifier,
        Some(shared_closed_flat(cx)?.as_ref()),
        || closed_flat_oriented(cx),
        mode,
        None,
        resolved,
    )
    .map(|(budgets, _, _)| budgets)
}

type OrientedCounts = BTreeMap<(FlatLink, Option<bool>), u128>;
type OpticalAssessment = (OpticalBudgets, ClassStats, bool);

/// Use type counts while they determine the optical result. Reconstruct the
/// physical origins only when an end mode or the direction changes a verdict.
fn assess_links(
    classifier: &Classifier<'_, '_>,
    canonical: Option<&BTreeMap<FlatLink, u128>>,
    origins: impl FnOnce() -> Result<OrientedCounts>,
    mode: ConstraintMode,
    side: Option<&SideInput<'_>>,
    resolved: Option<&ResolvedLinkModes>,
) -> Result<OpticalAssessment> {
    if let Some(links) = canonical {
        let counts = links.iter().map(|(link, count)| (link, None, count));
        if let Some(budgets) = optical_budgets_core(classifier, counts, mode, side, resolved, true)?
        {
            return Ok(budgets);
        }
    }
    let oriented = origins()?;
    let counts = oriented
        .iter()
        .map(|((link, orientation), count)| (link, *orientation, count));
    optical_budgets_core(classifier, counts, mode, side, resolved, false)?
        .context("physical link origins were already supplied")
}

/// Verifier entry point (`model_store::verify`) evaluating optical budgets purely from `StoredModel`.
#[cfg(test)]
pub(crate) fn optical_budgets_from_stored(
    stored: &StoredModel,
    mode: ConstraintMode,
    resolved: Option<&ResolvedLinkModes>,
    verified: Option<super::paths::ClosedPathClasses>,
) -> Result<(OpticalBudgets, ClassStats, bool)> {
    const ROUTE_TABLES: [Table; 5] = [
        Table::CableTypes,
        Table::Cables,
        Table::PassiveMaps,
        Table::Faces,
        Table::Nets,
    ];
    let has_missing_variant_rows = stored.model.terms.iter().any(|(&term, info)| {
        info.variant_of.is_some()
            && ROUTE_TABLES.iter().any(|&table| {
                let start = fabric_model::normalized::RowKey {
                    term,
                    table,
                    key: String::new(),
                };
                let has_own = stored
                    .model
                    .rows
                    .range(start..)
                    .next()
                    .is_some_and(|(k, _)| k.term == term && k.table == table);
                if has_own {
                    return false;
                }
                let mut cur = info.variant_of;
                while let Some(base) = cur {
                    let b_start = fabric_model::normalized::RowKey {
                        term: base,
                        table,
                        key: String::new(),
                    };
                    if stored
                        .model
                        .rows
                        .range(b_start..)
                        .next()
                        .is_some_and(|(k, _)| k.term == base && k.table == table)
                    {
                        return true;
                    }
                    cur = stored.model.terms.get(&base).and_then(|t| t.variant_of);
                }
                false
            })
    });
    let materialized_buf = if has_missing_variant_rows {
        let mut materialized = stored.clone();
        let variant_terms: Vec<TermKey> = materialized
            .model
            .terms
            .iter()
            .filter_map(|(&term, info)| info.variant_of.map(|_| term))
            .collect();
        for term in variant_terms {
            for table in ROUTE_TABLES {
                let start = fabric_model::normalized::RowKey {
                    term,
                    table,
                    key: String::new(),
                };
                let has_own = materialized
                    .model
                    .rows
                    .range(start..)
                    .next()
                    .is_some_and(|(k, _)| k.term == term && k.table == table);
                if has_own {
                    continue;
                }
                let mut cur = materialized
                    .model
                    .terms
                    .get(&term)
                    .and_then(|t| t.variant_of);
                while let Some(base) = cur {
                    let b_start = fabric_model::normalized::RowKey {
                        term: base,
                        table,
                        key: String::new(),
                    };
                    let inherited: Vec<(String, serde_json::Value)> = materialized
                        .model
                        .rows
                        .range(b_start..)
                        .take_while(|(k, _)| k.term == base && k.table == table)
                        .map(|(k, v)| (k.key.clone(), v.clone()))
                        .collect();
                    if !inherited.is_empty() {
                        for (key, value) in inherited {
                            materialized.model.rows.insert(
                                fabric_model::normalized::RowKey { term, table, key },
                                value,
                            );
                        }
                        break;
                    }
                    cur = materialized
                        .model
                        .terms
                        .get(&base)
                        .and_then(|t| t.variant_of);
                }
            }
        }
        Some(materialized)
    } else {
        None
    };
    let stored = materialized_buf.as_ref().unwrap_or(stored);
    let mut classifier = Classifier::new_stored(stored)?;
    if let Some(resolved) = resolved {
        for (ty, chosen_mode) in &resolved.type_overrides {
            if let Some(bound) = classifier.bounds.get_mut(ty) {
                if bound.modes.contains_key(chosen_mode) {
                    let mut narrowed = (**bound).clone();
                    narrowed.modes.retain(|name, _| name == chosen_mode);
                    for terminal in &mut narrowed.specification.terminals {
                        terminal.modes.retain(|name| name == chosen_mode);
                    }
                    *bound = Arc::new(narrowed);
                }
            }
        }
    }
    // These counts have already been reconstructed from this model's normalized
    // wiring during bandwidth verification. A materialized candidate must use
    // its own routes, and polarity-sensitive classes still need physical origins.
    let counts = if let Some(classes) = verified.filter(|_| materialized_buf.is_none()) {
        let mut links = BTreeMap::<FlatLink, u128>::new();
        for (term, local) in classes {
            let copies = stored
                .model
                .placement_counts
                .get(&term)
                .copied()
                .unwrap_or(0);
            if copies == 0 {
                continue;
            }
            for (link, count) in local {
                let count = copies
                    .checked_mul(u128::from(count))
                    .context("optical link count overflow")?;
                let total = links.entry(link).or_default();
                *total = total
                    .checked_add(count)
                    .context("optical link count overflow")?;
            }
        }
        Some(links)
    } else {
        None
    };
    assess_links(
        &classifier,
        counts.as_ref(),
        || closed_flat_oriented_from_stored(stored),
        mode,
        None,
        resolved,
    )
}

fn optical_budgets_core<'a>(
    classifier: &Classifier<'_, '_>,
    closed_oriented: impl Iterator<Item = (&'a FlatLink, Option<bool>, &'a u128)>,
    mode: ConstraintMode,
    side: Option<&SideInput<'_>>,
    resolved: Option<&ResolvedLinkModes>,
    prove_orientation: bool,
) -> Result<Option<OpticalAssessment>> {
    let mut stats = ClassStats::default();
    let orientation_unresolved = false;
    #[derive(Default)]
    struct Entry {
        links: u128,
        ends: std::collections::HashSet<(TermKey, u32)>,
    }
    impl Entry {
        fn add(&mut self, link: &FlatLink, n: u128) {
            self.links += n;
            self.ends.insert(link.a);
            self.ends.insert(link.b);
        }
    }
    let mut classes: BTreeMap<OwnedKey, Entry> = BTreeMap::new();

    if let Some(side) = side {
        // Test oracle path: coalesce `(FlatLink, Option<bool>)` by `FlatLink` for `(s.variants)`.
        let mut closed: BTreeMap<FlatLink, u128> = BTreeMap::new();
        let mut fallback_oriented: BTreeMap<FlatLink, Vec<(Option<bool>, u128)>> = BTreeMap::new();
        for (link, orientation, count) in closed_oriented {
            *closed.entry(link.clone()).or_default() += *count;
            fallback_oriented
                .entry(link.clone())
                .or_default()
                .push((orientation, *count));
        }
        for (link, count) in &closed {
            stats.links += count;
            stats.tuples += 1;
            let first = classifier.classify(link, true, None)?;
            if first.by_constraint {
                stats.by_constraint_tuples += 1;
            }
            if first.split {
                stats.split_tuples += 1;
            }
            if !first.fiber {
                continue;
            }
            stats.fiber_links += count;
            let mut add = |key: OwnedKey, n| classes.entry(key).or_default().add(link, n);
            if !first.split && !first.by_constraint {
                add(first.key, *count);
                continue;
            }
            if let Some(variants) = (side.variants)(link) {
                anyhow::ensure!(
                    variants.iter().map(|v| v.count).sum::<u128>() == *count,
                    "the connections of a tuple are not its links"
                );
                for v in variants {
                    let c = classifier.classify(
                        link,
                        v.src_first,
                        v.modes.as_ref().map(|(a, b)| (a.as_str(), b.as_str())),
                    )?;
                    add(c.key, v.count);
                }
            } else {
                for (orientation, n) in &fallback_oriented[link] {
                    let src_first = classifier.orientation_src_first(link, *orientation);
                    let modes = if first.by_constraint {
                        classifier.configured_end_modes(link, src_first)
                    } else {
                        None
                    };
                    if first.by_constraint && modes.is_none() {
                        stats.unresolved_split += 1;
                        let c = classifier.classify(link, src_first, None)?;
                        add(c.key, *n);
                    } else {
                        let c = classifier.classify(
                            link,
                            src_first,
                            modes.as_ref().map(|(a, b)| (a.as_str(), b.as_str())),
                        )?;
                        add(c.key, *n);
                    }
                }
            }
        }
    } else {
        // Optical polarity reads a port's mode and evidence of named lanes.
        // The actual port stays on the class for the physical witness search.
        let mut port_classes = HashMap::new();
        let mut distinct_ends = BTreeMap::new();
        let mut port_class = |end| {
            *port_classes.entry(end).or_insert_with(|| {
                let id = distinct_ends.len();
                *distinct_ends
                    .entry((classifier.end_key(end), classifier.evidenced(end)))
                    .or_insert(id)
            })
        };
        let mut programs = HashMap::new();
        for (link, orientation, count) in closed_oriented {
            stats.links += count;
            stats.tuples += 1;
            let src_first = classifier.orientation_src_first(link, orientation);
            let key = (
                port_class(link.a),
                port_class(link.b),
                link.steps.as_slice(),
                src_first,
            );
            let first = match programs.entry(key) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(classifier.classify(link, src_first, None)?)
                }
            };
            if prove_orientation
                && first.fiber
                && !matches!(link.steps.as_slice(), [step] if step.cable)
                && (first.by_constraint
                    || (first.split && first.key != classifier.classify(link, false, None)?.key))
            {
                return Ok(None);
            }
            if first.by_constraint {
                stats.by_constraint_tuples += 1;
            }
            if first.split {
                stats.split_tuples += 1;
            }
            if !first.fiber {
                continue;
            }
            stats.fiber_links += count;
            let mut add = |key: &OwnedKey, n: u128| {
                if n > 0 {
                    let entry = match classes.get_mut(key) {
                        Some(entry) => entry,
                        None => classes.entry(key.clone()).or_default(),
                    };
                    entry.add(link, n);
                }
            };
            if !first.by_constraint {
                add(&first.key, *count);
                continue;
            }
            let splits = resolved.and_then(|r| {
                r.link_splits
                    .get(&(link.clone(), orientation))
                    .or_else(|| r.link_splits.get(&(link.clone(), None)))
            });
            let mut used = 0u128;
            if let Some(splits) = splits {
                for ((a, b), n) in splits {
                    let c = classifier.classify(link, src_first, Some((a.as_str(), b.as_str())))?;
                    add(&c.key, *n);
                    used += *n;
                }
            }
            anyhow::ensure!(
                used <= *count,
                "resolved bandwidth/mode link split count {used} exceeds tuple count {count}"
            );
            let remaining = *count - used;
            if remaining > 0 {
                match classifier.configured_end_modes(link, src_first) {
                    Some((a, b)) => {
                        let c =
                            classifier.classify(link, src_first, Some((a.as_str(), b.as_str())))?;
                        add(&c.key, remaining);
                    }
                    None => {
                        stats.unresolved_split += 1;
                        add(&first.key, remaining);
                    }
                }
            }
        }
    }

    stats.classes = classes.len();
    let specifications: HashMap<&str, &ComponentSpecification> = classifier
        .bounds
        .values()
        .map(|b| (b.specification.id.as_str(), &b.specification))
        .collect();
    let pair_losses: HashMap<&str, Option<u64>> = classifier
        .pair_losses
        .iter()
        .map(|(k, v)| (k.as_str(), *v))
        .collect();
    let mut out = Vec::with_capacity(classes.len());
    let mut counts = (0usize, 0usize);
    for ((from, to, steps, polarity), entry) in &classes {
        let key: OwnedKey = (from.clone(), to.clone(), steps.clone(), *polarity);
        let least = classifier.least_link(
            &key,
            &entry.ends,
            side.map(|s| s.modes_at),
            resolved,
            &mut counts,
        )?;
        let (name, walk) = match least {
            Some(l) => ((l.src, l.dst), l.walk),
            None => {
                stats.unlocated += 1;
                (("".to_owned(), "".to_owned()), None)
            }
        };
        fn end(e: &OwnedEnd) -> EndKey<'_> {
            EndKey {
                specification: &e.specification,
                mode: &e.mode,
            }
        }
        let keys: Vec<StepKey<'_>> = steps
            .iter()
            .map(|s| StepKey {
                kind: s.kind,
                specification: &s.specification,
                length_nm: s.length_nm,
                front: &s.front,
                back: &s.back,
            })
            .collect();
        out.push(optical::assess(
            &specifications,
            &pair_losses,
            end(from),
            end(to),
            &keys,
            *polarity,
            Tally {
                links: u64::try_from(entry.links).context("link count overflows")?,
                first: (&name.0, &name.1),
                walk,
            },
        )?);
    }
    stats.search_paths = counts.0;
    stats.search_pops = counts.1;
    Ok(Some((
        OpticalBudgets {
            constraints: mode,
            classes: out,
        },
        stats,
        orientation_unresolved,
    )))
}

pub(crate) fn closed_link_crossing_cable(
    source: &super::routes::ModelSource<'_>,
    cable_types: &BTreeMap<fabric_model::normalized::TermKey, super::routes::CableTypeRow>,
    owner: fabric_model::normalized::TermKey,
    chain: &[super::LocalCell],
    ty: fabric_model::normalized::TermKey,
) -> Result<
    Option<(
        FlatLink,
        Vec<(fabric_model::normalized::TermKey, Vec<super::LocalCell>)>,
        usize,
    )>,
> {
    Ok(
        closed_link_crossing_cable_with_ends(source, cable_types, owner, chain, ty)?
            .map(|(link, link_cables, cable_step_idx, _, _)| (link, link_cables, cable_step_idx)),
    )
}

pub(crate) fn closed_link_crossing_cable_with_ends(
    source: &super::routes::ModelSource<'_>,
    cable_types: &BTreeMap<fabric_model::normalized::TermKey, super::routes::CableTypeRow>,
    owner: fabric_model::normalized::TermKey,
    chain: &[super::LocalCell],
    ty: fabric_model::normalized::TermKey,
) -> Result<
    Option<(
        FlatLink,
        Vec<(fabric_model::normalized::TermKey, Vec<super::LocalCell>)>,
        usize,
        Vec<super::LocalCell>,
        Vec<super::LocalCell>,
    )>,
> {
    use super::internal::LocalPin;
    use super::wiring::{is_end, lane_path_from, net_ends, Pinned, Step, Structure, WireSource};
    use fabric_model::normalized::TermKey;
    use fabric_verilog::specification::ComponentKind;

    let Some(cab_row) = cable_types.get(&ty) else {
        return Ok(None);
    };
    let type_of = |ch: &[super::LocalCell]| source.term_at(owner, ch);
    for &pin_a in cab_row.ends.first().map_or(&[][..], |e| e.pins.as_slice()) {
        let Ok(Some(pin_b)) = source.cable_partner(ty, LocalPin(pin_a)) else {
            continue;
        };
        let side_end = |pin: LocalPin| -> Result<
            Option<(
                TermKey,
                u32,
                Vec<StepSig>,
                Vec<(TermKey, Vec<super::LocalCell>)>,
                Vec<super::LocalCell>,
            )>,
        > {
            let p = Pinned {
                chain: chain.to_vec(),
                pin,
            };
            let Some(ends) = net_ends(source, owner, &p)? else {
                return Ok(None);
            };
            let others: Vec<_> = ends
                .iter()
                .filter(|e| e.leaf != p && is_end(e.kind))
                .collect();
            let [other] = others.as_slice() else {
                return Ok(None);
            };
            if other.kind.is_device()
                || (super::wiring::ends_a_cable(other.kind)
                    && other.outer.as_ref() == Some(&other.leaf))
            {
                let dty = type_of(&other.leaf.chain);
                return Ok(Some((
                    dty,
                    other.leaf.pin.0,
                    Vec::new(),
                    Vec::new(),
                    other.leaf.chain.clone(),
                )));
            }
            if other.kind == ComponentKind::Panel {
                let pty = type_of(&other.leaf.chain);
                let Some(across) = source.panel_across(pty, other.leaf.pin)? else {
                    return Ok(None);
                };
                let mut steps = vec![StepSig {
                    cable: false,
                    ty: pty,
                    pin_in: other.leaf.pin.0,
                    pin_out: across.0,
                }];
                let mut cables = Vec::new();
                let next_pin = Pinned {
                    chain: other.leaf.chain.clone(),
                    pin: across,
                };
                if let Some(lane) = lane_path_from(source, owner, &next_pin)? {
                    for s in &lane.steps {
                        match s {
                            Step::Segment { cable, from, to } => {
                                cables.push((owner, cable.clone()));
                                steps.push(StepSig {
                                    cable: true,
                                    ty: type_of(cable),
                                    pin_in: from.0,
                                    pin_out: to.0,
                                });
                            }
                            Step::Crossing { panel, from, to } => steps.push(StepSig {
                                cable: false,
                                ty: type_of(panel),
                                pin_in: from.0,
                                pin_out: to.0,
                            }),
                        }
                    }
                    let dty = type_of(&lane.end.chain);
                    return Ok(Some((
                        dty,
                        lane.end.pin.0,
                        steps,
                        cables,
                        lane.end.chain.clone(),
                    )));
                }
            }
            Ok(None)
        };
        let (
            Some((a_ty, a_pin, mut left_steps, mut left_cables, a_chain)),
            Some((b_ty, b_pin, right_steps, right_cables, b_chain)),
        ) = (side_end(LocalPin(pin_a))?, side_end(pin_b)?)
        else {
            continue;
        };
        left_steps.reverse();
        for s in &mut left_steps {
            std::mem::swap(&mut s.pin_in, &mut s.pin_out);
        }
        left_cables.reverse();
        let cable_step_idx = left_cables.len();
        let mut steps = left_steps;
        steps.push(StepSig {
            cable: true,
            ty,
            pin_in: pin_a,
            pin_out: pin_b.0,
        });
        steps.extend(right_steps);
        let mut link_cables = left_cables;
        link_cables.push((owner, chain.to_vec()));
        link_cables.extend(right_cables);
        let link = FlatLink {
            a: (a_ty, a_pin),
            steps,
            b: (b_ty, b_pin),
        };
        return Ok(Some((link, link_cables, cable_step_idx, a_chain, b_chain)));
    }
    Ok(None)
}

#[path = "path_classes/stored_logical.rs"]
mod stored_logical;

#[path = "path_classes/term_latency.rs"]
mod term_latency;
pub use term_latency::term_edge_work_on_this_thread;
pub(super) use term_latency::with_term_edges;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::paths::PathTable;
    use fabric_model::normalized::{Cell, Model, Term};
    use serde_json::json;
    use std::cmp::Ordering;

    #[test]
    fn lca_origin_comparison_orders_deep_split_chains_without_listing_placements() {
        let mut model: Model = Model {
            terms: BTreeMap::new(),
            placements: Vec::new(),
            placement_counts: BTreeMap::new(),
            variant_contexts: BTreeMap::new(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            rows: BTreeMap::new(),
            cells: BTreeMap::new(),
            placement_overrides: Vec::new(),
            root: TermKey(0),
            root_facts: BTreeMap::new(),
            present: Default::default(),
            orders: BTreeMap::new(),
            components_indexed: false,
            ranks: BTreeMap::new(),
        };
        model.terms.insert(
            TermKey(0),
            Term {
                label: "top".into(),
                variant_of: None,
                reason: None,
            },
        );
        model.terms.insert(
            TermKey(1),
            Term {
                label: "leaf".into(),
                variant_of: None,
                reason: None,
            },
        );
        model.placement_counts.insert(TermKey(0), 1);
        model.placement_counts.insert(TermKey(1), 12);
        let mut cells = Vec::new();
        for i in 0..12 {
            cells.push(Cell {
                name: format!("c[{i}]"),
                child: TermKey(1),
                specification: None,
                original_module: "leaf".into(),
                source: String::new(),
            });
        }
        model.cells.insert(TermKey(0), cells);
        model.cells.insert(TermKey(1), Vec::new());
        for (pin, id) in [(0u32, "p0"), (1, "nic_b"), (2, "nic_a")] {
            model.rows.insert(
                fabric_model::normalized::RowKey {
                    term: TermKey(1),
                    table: Table::Faces,
                    key: id.to_owned(),
                },
                json!({"pin": pin, "fabric_port": false}),
            );
        }

        crate::build::bandwidth::reset_listed();
        let before_flat = crate::model_store::flat_expansions_on_this_thread();
        let source = ModelSource::new(&model, &model);
        let table = PathTable::new_oriented();

        let top_c2_p2 = table.origin(TermKey(0), Some(LocalCell(2)), None, 2);
        let top_c10_p2 = table.origin(TermKey(0), Some(LocalCell(10)), None, 2);
        let top_c2_p10 = table.origin(TermKey(0), Some(LocalCell(2)), None, 1);

        // Natural path order: c[2] < c[10] (unlike ASCII lexicographic "c[10]" < "c[2]").
        assert_eq!(
            table
                .compare_origins_lca(&source, top_c2_p2, top_c10_p2)
                .unwrap(),
            Ordering::Less
        );
        assert_eq!(
            table
                .compare_origins_lca(&source, top_c10_p2, top_c2_p2)
                .unwrap(),
            Ordering::Greater
        );
        // Same cell chain compares terminal IDs in natural numeric order: p2 < p10.
        assert_eq!(
            table
                .compare_origins_lca(&source, top_c2_p2, top_c2_p10)
                .unwrap(),
            Ordering::Less
        );
        assert_eq!(
            table
                .compare_origins_lca(&source, top_c2_p2, top_c2_p2)
                .unwrap(),
            Ordering::Equal
        );
        assert_eq!(crate::build::bandwidth::placements_listed(), 0);
        assert_eq!(crate::build::bandwidth::placements_enumerated(), 0);
        assert_eq!(
            crate::model_store::flat_expansions_on_this_thread(),
            before_flat
        );
    }

    #[test]
    fn resolve_override_modes_prefers_outermost_root_override() {
        use crate::build::wiring::{LanePath, Pinned, Step};
        use fabric_model::normalized::{Cell, Model, Term};

        let mut model = Model {
            terms: BTreeMap::new(),
            placements: Vec::new(),
            placement_counts: BTreeMap::new(),
            variant_contexts: BTreeMap::new(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            rows: BTreeMap::new(),
            cells: BTreeMap::new(),
            placement_overrides: Vec::new(),
            root: TermKey(0),
            root_facts: BTreeMap::new(),
            present: Default::default(),
            orders: BTreeMap::new(),
            components_indexed: false,
            ranks: BTreeMap::new(),
        };
        for (id, label) in [(0, "top"), (1, "pod"), (2, "cab"), (3, "dev")] {
            model.terms.insert(
                TermKey(id),
                Term {
                    label: label.into(),
                    variant_of: None,
                    reason: None,
                },
            );
        }
        model.cells.insert(
            TermKey(0),
            vec![Cell {
                name: "p0".into(),
                child: TermKey(1),
                specification: None,
                original_module: "pod".into(),
                source: String::new(),
            }],
        );
        model.cells.insert(
            TermKey(1),
            vec![
                Cell {
                    name: "c0".into(),
                    child: TermKey(2),
                    specification: Some("fx.cab.v1".into()),
                    original_module: "cab".into(),
                    source: String::new(),
                },
                Cell {
                    name: "d0".into(),
                    child: TermKey(3),
                    specification: Some("fx.dev.v1".into()),
                    original_module: "dev".into(),
                    source: String::new(),
                },
                Cell {
                    name: "d1".into(),
                    child: TermKey(3),
                    specification: Some("fx.dev.v1".into()),
                    original_module: "dev".into(),
                    source: String::new(),
                },
            ],
        );
        model.cells.insert(TermKey(2), Vec::new());
        model.cells.insert(TermKey(3), Vec::new());
        let dev_spec = json!({
            "id": "fx.dev.v1",
            "revision": "1",
            "kind": "switch",
            "switch_tier": "leaf",
            "source": {"title": "t", "reference": "r", "revision": "1"},
            "modes": [
                {"id": "m50", "generation": 1, "protocol": "ethernet", "rate_bps": {"literal": 50_000_000_000u64}, "lanes": {"literal": 1}},
                {"id": "m100", "generation": 1, "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}
            ],
            "interfaces": {"p": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["nic0"]}}},
            "terminals": [{"id": "nic0", "logical_index": 0, "connector": "LcDuplex", "modes": ["m50", "m100"]}]
        });
        let cab_spec = json!({
            "id": "fx.cab.v1",
            "revision": "1",
            "kind": "cable",
            "source": {"title": "t", "reference": "r", "revision": "1"},
            "modes": [
                {"id": "m50", "generation": 1, "protocol": "ethernet", "rate_bps": {"literal": 50_000_000_000u64}, "lanes": {"literal": 1}},
                {"id": "m100", "generation": 1, "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}
            ],
            "interfaces": {
                "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["a"]}},
                "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b"]}}
            },
            "terminals": [
                {"id": "a", "logical_index": 0, "connector": "LcDuplex", "modes": ["m50", "m100"]},
                {"id": "b", "logical_index": 1, "connector": "LcDuplex", "modes": ["m50", "m100"]}
            ],
            "cable": {"medium": "copper", "positions": {"literal": 2}},
            "facts": {"length": {"value": {"literal": 2}, "unit": "meters"}}
        });
        let mut bindings = crate::model_store::TermBindings::default();
        bindings.specifications.insert("fx.dev.v1".into(), dev_spec);
        bindings.specifications.insert("fx.cab.v1".into(), cab_spec);
        let modes_json = json!({
            "m50": {"generation": 1, "protocol": "ethernet", "rate_bps": 50_000_000_000u64, "lanes": 1},
            "m100": {"generation": 1, "protocol": "ethernet", "rate_bps": 100_000_000_000u64, "lanes": 1}
        });
        bindings.bindings.insert(
            "b.dev".into(),
            json!({"specification_id": "fx.dev.v1", "facts": {}, "modes": modes_json}),
        );
        bindings.bindings.insert(
            "b.cab".into(),
            json!({"specification_id": "fx.cab.v1", "facts": {}, "modes": modes_json}),
        );
        bindings.terms.insert(TermKey(3), "b.dev".into());
        bindings.terms.insert(TermKey(2), "b.cab".into());
        let stored = crate::model_store::StoredModel {
            from_physical_snapshot: false,
            model,
            graph: Default::default(),
            bindings,
            producer: Default::default(),
            sources: Vec::new(),
            checks: Vec::new(),
            instances: 0,
            tool_version: String::new(),
            evidence_level: String::new(),
        };
        let classifier = Classifier::new_stored(&stored).unwrap();
        let source = ModelSource::new(&stored.model, &stored.model);
        let link = FlatLink {
            a: (TermKey(3), 0),
            steps: vec![StepSig {
                cable: true,
                ty: TermKey(2),
                pin_in: 0,
                pin_out: 1,
            }],
            b: (TermKey(3), 0),
        };
        let lane_path = LanePath {
            start: Pinned {
                chain: vec![LocalCell(0), LocalCell(1)],
                pin: LocalPin(0),
            },
            steps: vec![Step::Segment {
                cable: vec![LocalCell(0), LocalCell(0)],
                from: LocalPin(0),
                to: LocalPin(1),
            }],
            end: Pinned {
                chain: vec![LocalCell(0), LocalCell(2)],
                pin: LocalPin(0),
            },
        };
        let mut resolved = ResolvedLinkModes::default();
        resolved.cable_overrides.insert(
            (TermKey(0), vec![LocalCell(0), LocalCell(0)]),
            "m100".into(),
        );
        resolved
            .cable_overrides
            .insert((TermKey(1), vec![LocalCell(0)]), "m50".into());
        assert_eq!(
            classifier.resolve_override_modes(
                &source,
                TermKey(0),
                &link,
                &lane_path,
                Some(&resolved),
            ),
            Some(("m100".into(), "m100".into()))
        );
    }

    #[test]
    fn optical_budgets_split_and_by_constraint_lca_parity() {
        use fabric_model::normalized::{Cell, Model, Term};

        let mut model = Model {
            terms: BTreeMap::new(),
            placements: Vec::new(),
            placement_counts: BTreeMap::new(),
            variant_contexts: BTreeMap::new(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            rows: BTreeMap::new(),
            cells: BTreeMap::new(),
            placement_overrides: Vec::new(),
            root: TermKey(0),
            root_facts: BTreeMap::new(),
            present: Default::default(),
            orders: BTreeMap::new(),
            components_indexed: false,
            ranks: BTreeMap::new(),
        };
        for (id, label, count) in [
            (0u32, "top", 1u128),
            (1, "pod", 2),
            (2, "cab", 2),
            (3, "dev_a", 2),
            (4, "dev_b", 2),
        ] {
            model.terms.insert(
                TermKey(id),
                Term {
                    label: label.into(),
                    variant_of: None,
                    reason: None,
                },
            );
            model.placement_counts.insert(TermKey(id), count);
            model.cells.insert(TermKey(id), Vec::new());
        }
        // Cell names intentionally test natural numeric order c[2] < c[10] (vs ASCII "c[10]" < "c[2]").
        model.cells.insert(
            TermKey(0),
            vec![
                Cell {
                    name: "c[10]".into(),
                    child: TermKey(1),
                    specification: None,
                    original_module: "pod".into(),
                    source: String::new(),
                },
                Cell {
                    name: "c[2]".into(),
                    child: TermKey(1),
                    specification: None,
                    original_module: "pod".into(),
                    source: String::new(),
                },
            ],
        );
        model.cells.insert(
            TermKey(1),
            vec![
                Cell {
                    name: "cab0".into(),
                    child: TermKey(2),
                    specification: Some("fx.cab_hybrid.v1".into()),
                    original_module: "cab".into(),
                    source: String::new(),
                },
                Cell {
                    name: "da".into(),
                    child: TermKey(3),
                    specification: Some("fx.dev_lc.v1".into()),
                    original_module: "dev_a".into(),
                    source: String::new(),
                },
                Cell {
                    name: "db".into(),
                    child: TermKey(4),
                    specification: Some("fx.dev_mpo.v1".into()),
                    original_module: "dev_b".into(),
                    source: String::new(),
                },
            ],
        );
        model.rows.insert(
            fabric_model::normalized::RowKey {
                term: TermKey(0),
                table: Table::Nets,
                key: "nets".into(),
            },
            json!({"nets": [], "stubs": [], "exports": {}}),
        );
        model.rows.insert(
            fabric_model::normalized::RowKey {
                term: TermKey(1),
                table: Table::Nets,
                key: "nets".into(),
            },
            json!({
                "nets": [
                    [0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0],
                    [0, 1, 0, 2, 0, 0, 0, 1, 0, 0, 1, 0]
                ],
                "stubs": [],
                "exports": {}
            }),
        );
        model.rows.insert(
            fabric_model::normalized::RowKey {
                term: TermKey(2),
                table: Table::Nets,
                key: "nets".into(),
            },
            json!({"kind": "cable", "nets": [], "stubs": [], "exports": {}}),
        );
        model.rows.insert(
            fabric_model::normalized::RowKey {
                term: TermKey(3),
                table: Table::Nets,
                key: "nets".into(),
            },
            json!({"kind": "switch", "nets": [], "stubs": [], "exports": {}}),
        );
        model.rows.insert(
            fabric_model::normalized::RowKey {
                term: TermKey(4),
                table: Table::Nets,
                key: "nets".into(),
            },
            json!({"kind": "switch", "nets": [], "stubs": [], "exports": {}}),
        );
        model.rows.insert(
            fabric_model::normalized::RowKey {
                term: TermKey(2),
                table: Table::CableTypes,
                key: "cable".into(),
            },
            serde_json::to_value(CableTypeRow {
                medium: CableMedium::Fiber,
                positions: 2,
                lane_positions: 2,
                length_nm: Some(fabric_model::Length::from_nm(10_000_000_000)),
                length_unknown: None,
                polarity: None,
                part: None,
                terminals: vec!["a".into(), "b".into()],
                ends: vec![
                    crate::build::routes::EndType {
                        name: "a".into(),
                        pins: vec![0],
                        connector: "LcDuplex".into(),
                        mates_itself: true,
                    },
                    crate::build::routes::EndType {
                        name: "b".into(),
                        pins: vec![1],
                        connector: "Mpo12".into(),
                        mates_itself: true,
                    },
                ],
                lane_map: vec![0],
                binary_map: None,
                harness: None,
                service_resources: Vec::new(),
            })
            .unwrap(),
        );
        model.rows.insert(
            fabric_model::normalized::RowKey {
                term: TermKey(3),
                table: Table::Faces,
                key: "p0".into(),
            },
            json!({"pin": 0, "fabric_port": false}),
        );
        model.rows.insert(
            fabric_model::normalized::RowKey {
                term: TermKey(4),
                table: Table::Faces,
                key: "p0".into(),
            },
            json!({"pin": 0, "fabric_port": false}),
        );

        let modes = json!([
            {"id": "m50", "generation": 1, "protocol": "ethernet", "rate_bps": {"literal": 50_000_000_000u64}, "lanes": {"literal": 1}},
            {"id": "m100", "generation": 1, "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}
        ]);
        let dev_lc = json!({
            "id": "fx.dev_lc.v1", "revision": "1", "kind": "switch", "switch_tier": "leaf",
            "source": {"title": "t", "reference": "r", "revision": "1"},
            "modes": modes,
            "interfaces": {"p": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["p0"]}}},
            "terminals": [{"id": "p0", "logical_index": 0, "connector": "LcDuplex", "modes": ["m50", "m100"]}]
        });
        let dev_mpo = json!({
            "id": "fx.dev_mpo.v1", "revision": "1", "kind": "switch", "switch_tier": "leaf",
            "source": {"title": "t", "reference": "r", "revision": "1"},
            "modes": modes,
            "interfaces": {"p": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["p0"]}}},
            "terminals": [{"id": "p0", "logical_index": 0, "connector": "Mpo12", "modes": ["m50", "m100"]}]
        });
        let cab_hybrid = json!({
            "id": "fx.cab_hybrid.v1", "revision": "1", "kind": "cable",
            "source": {"title": "t", "reference": "r", "revision": "1"},
            "modes": modes,
            "interfaces": {
                "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["a"]}},
                "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b"]}}
            },
            "terminals": [
                {"id": "a", "logical_index": 0, "connector": "LcDuplex", "modes": ["m50", "m100"]},
                {"id": "b", "logical_index": 1, "connector": "Mpo12", "modes": ["m50", "m100"]}
            ],
            "cable": {"medium": "fiber", "positions": {"literal": 2}},
            "facts": {"length": {"value": {"literal": 10}, "unit": "meters"}}
        });
        let modes_bound = json!({
            "m50": {"generation": 1, "protocol": "ethernet", "rate_bps": 50_000_000_000u64, "lanes": 1},
            "m100": {"generation": 1, "protocol": "ethernet", "rate_bps": 100_000_000_000u64, "lanes": 1}
        });
        let mut bindings = crate::model_store::TermBindings::default();
        bindings
            .specifications
            .insert("fx.dev_lc.v1".into(), dev_lc);
        bindings
            .specifications
            .insert("fx.dev_mpo.v1".into(), dev_mpo);
        bindings
            .specifications
            .insert("fx.cab_hybrid.v1".into(), cab_hybrid);
        bindings.bindings.insert(
            "b.dev_lc".into(),
            json!({"specification_id": "fx.dev_lc.v1", "facts": {}, "modes": modes_bound}),
        );
        bindings.bindings.insert(
            "b.dev_mpo".into(),
            json!({"specification_id": "fx.dev_mpo.v1", "facts": {}, "modes": modes_bound}),
        );
        bindings.bindings.insert(
            "b.cab_hybrid".into(),
            json!({"specification_id": "fx.cab_hybrid.v1", "facts": {}, "modes": modes_bound}),
        );
        bindings.terms.insert(TermKey(2), "b.cab_hybrid".into());
        bindings.terms.insert(TermKey(3), "b.dev_lc".into());
        bindings.terms.insert(TermKey(4), "b.dev_mpo".into());

        let stored = crate::model_store::StoredModel {
            from_physical_snapshot: false,
            model,
            graph: Default::default(),
            bindings,
            producer: Default::default(),
            sources: Vec::new(),
            checks: Vec::new(),
            instances: 0,
            tool_version: String::new(),
            evidence_level: String::new(),
        };

        let link = FlatLink {
            a: (TermKey(3), 0),
            steps: vec![StepSig {
                cable: true,
                ty: TermKey(2),
                pin_in: 0,
                pin_out: 1,
            }],
            b: (TermKey(4), 0),
        };
        let mut resolved = ResolvedLinkModes::default();
        resolved.link_splits.insert(
            (link.clone(), None),
            vec![
                (("m50".into(), "m50".into()), 1),
                (("m100".into(), "m100".into()), 1),
            ],
        );
        // c[10] is cell index 0 in top, c[2] is cell index 1 in top.
        resolved
            .cable_overrides
            .insert((TermKey(0), vec![LocalCell(1), LocalCell(0)]), "m50".into());
        resolved.cable_overrides.insert(
            (TermKey(0), vec![LocalCell(0), LocalCell(0)]),
            "m100".into(),
        );

        crate::build::bandwidth::reset_listed();
        let before_flat = crate::model_store::flat_expansions_on_this_thread();
        let (budgets, stats, orientation_unresolved) = optical_budgets_from_stored(
            &stored,
            fabric_model::optical::ConstraintMode::Strict,
            Some(&resolved),
            None,
        )
        .unwrap();
        assert!(!orientation_unresolved);
        assert_eq!(stats.split_tuples, 1);
        assert_eq!(stats.by_constraint_tuples, 1);
        assert_eq!(stats.unresolved_split, 0);
        assert_eq!(stats.unlocated, 0);
        assert_eq!(budgets.classes.len(), 2);
        let m50_class = budgets
            .classes
            .iter()
            .find(|c| c.from.mode == "m50")
            .expect("m50 class");
        let m100_class = budgets
            .classes
            .iter()
            .find(|c| c.from.mode == "m100")
            .expect("m100 class");
        assert_eq!(m50_class.links, 1);
        assert_eq!(m100_class.links, 1);
        assert_eq!(m50_class.worst_link, "c[2]/da/p0 -> c[2]/db/p0");
        assert_eq!(m100_class.worst_link, "c[10]/da/p0 -> c[10]/db/p0");
        assert_eq!(crate::build::bandwidth::placements_listed(), 0);
        assert_eq!(crate::build::bandwidth::placements_enumerated(), 0);
        assert_eq!(
            crate::model_store::flat_expansions_on_this_thread(),
            before_flat
        );
    }
}
