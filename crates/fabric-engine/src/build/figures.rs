//! `LinkFigures` and `ForwardingFigures` (RT-ARCH-814 step 4b.5c section 4): the latency figures
//! of the edges of the hop graph, from the types along a closed path.
//!
//! The flat `verilog_latency::Figures` weighs each edge of the hop graph by a figure: the
//! propagation of each cable, the internal latency of each passive part and the optic latency of
//! the mode at each end for a link, and half the forwarding latency of the port's mode for a
//! forwarding edge. Step 4b.6 folds the hop and latency bounds over terms and needs, per edge, the
//! figure's `lower` and whether it has a gap, and for the reported paths the parts, gaps and steps.
//!
//! A link's figure is read from the signature of the link ([`LinkFigSig`]: its two ends as
//! specification and mode, and its steps as specification and length) by the flat function
//! `link_figure`, in the orientation the connection reads (source to destination). It is
//! computed once per signature and orientation and never flipped: the gaps of a step are ordered,
//! so a reversed list is not the other orientation's list. `lower` and the set of gaps do not
//! depend on the orientation (the tests assert it); only the reported path needs it, and it gets
//! it from the pair's direction.
use super::path_classes::{Classifier, RateKey};
use super::paths::{FlatLink, StepSig};
use crate::verilog_latency::{forwarding_figure_of, link_figure, Figure, SigStep};
use crate::verilog_optical::{self as optical, EndKey};
use anyhow::Result;
use fabric_model::normalized::TermKey;
use fabric_verilog::specification::ComponentSpecification;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Which way a link is read: as its closed path is stored (the canonical form of the tuple), or
/// the other way round.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Orientation {
    AsStored,
    Reversed,
}

/// A link as the signature of its figure sees it: both ends and the steps from the first end.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LinkFigSig {
    pub from: (String, String),
    pub to: (String, String),
    pub(crate) steps: Vec<SigStep>,
}

impl LinkFigSig {
    fn reversed(&self) -> Self {
        Self {
            from: self.to.clone(),
            to: self.from.clone(),
            steps: self.steps.iter().rev().cloned().collect(),
        }
    }
}

/// What building the figures did, for the report.
#[derive(Debug, Default, Clone, Copy)]
pub struct FigureStats {
    pub figures_built: usize,
    pub memo_hits: usize,
}

/// The figures of the links of a design, by link signature and orientation.
pub struct LinkFigures<'c, 'a, 'b> {
    classifier: &'c Classifier<'a, 'b>,
    memo: Mutex<HashMap<(LinkFigSig, Orientation), Arc<Figure>>>,
    stats: Mutex<FigureStats>,
    type_defaults: bool,
}

impl<'c, 'a, 'b> LinkFigures<'c, 'a, 'b> {
    pub fn new(classifier: &'c Classifier<'a, 'b>) -> Self {
        Self {
            classifier,
            memo: Mutex::new(HashMap::new()),
            stats: Mutex::new(FigureStats::default()),
            type_defaults: classifier.has_only_domain_constraints(),
        }
    }

    pub fn stats(&self) -> FigureStats {
        *self.stats.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The signature of a closed path read from its end `a`. `modes` are the modes of the ends a
    /// constraint chooses, which only the flat resolution knows (see
    /// [`Classifier::classify`]).
    pub fn sig(&self, link: &FlatLink, modes: Option<(&str, &str)>) -> LinkFigSig {
        let (from, to) = self.classifier.ends_of(link, modes);
        LinkFigSig {
            from: (from.specification, from.mode),
            to: (to.specification, to.mode),
            steps: link.steps.iter().map(|s| self.sig_step(s)).collect(),
        }
    }

    /// Link optics and forwarding spokes may depend on the realized mode.
    /// A single operating mode in every cable type proves the configuration.
    pub(crate) fn resolved_sig(&self, link: &FlatLink) -> Option<LinkFigSig> {
        let mut needs_optic_mode = false;
        let mut needs_forwarding_mode = false;
        for (term, pin) in [link.a, link.b] {
            let Some(spec) = self.classifier.spec(term) else {
                continue;
            };
            if spec
                .terminals
                .get(pin as usize)
                .is_some_and(|terminal| terminal.modes.len() > 1)
            {
                needs_optic_mode |= spec.modes.iter().any(|mode| mode.optic_latency.is_some());
                needs_forwarding_mode |= spec.kind.forwards_network();
            }
        }
        if !(needs_optic_mode || needs_forwarding_mode) || !link.steps.iter().any(|step| step.cable)
        {
            return Some(self.sig(link, None));
        }
        let modes = match self.classifier.rate_key(link) {
            RateKey::Mode { modes, .. } => modes,
            // A configured cable also selects the forwarding mode at a
            // switch port, even when neither endpoint has an optic figure.
            RateKey::ByConstraint => {
                if !self.type_defaults {
                    return None;
                }
                // A closed tuple can be traversed in either orientation.
                // Equal selected end modes prove the same figures without
                // the concrete placement or a complete physical component.
                let modes = self.classifier.configured_end_modes(link, true)?;
                let reversed = self.classifier.configured_end_modes(link, false)?;
                return (modes == reversed).then(|| self.sig(link, Some((&modes.0, &modes.1))));
            }
            RateKey::Unbound | RateKey::Inconsistent => {
                return (!needs_optic_mode).then(|| self.sig(link, None));
            }
        };
        let (from, to) = self.classifier.selected_end_modes(link, &modes);
        Some(self.sig(link, Some((&from, &to))))
    }

    fn sig_step(&self, step: &StepSig) -> SigStep {
        SigStep {
            cable: step.cable,
            specification: self
                .classifier
                .spec(step.ty)
                .map_or(optical::UNBOUND.to_owned(), |s| s.id.clone()),
            length_nm: step
                .cable
                .then(|| self.classifier.cable_length_nm(step.ty))
                .flatten(),
        }
    }

    /// The figure of the link `sig` read in `orientation`.
    pub(crate) fn figure(&self, sig: &LinkFigSig, orientation: Orientation) -> Result<Arc<Figure>> {
        let key = (sig.clone(), orientation);
        if let Some(found) = self
            .memo
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
        {
            self.stats
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .memo_hits += 1;
            return Ok(Arc::clone(found));
        }
        let read = match orientation {
            Orientation::AsStored => sig.clone(),
            Orientation::Reversed => sig.reversed(),
        };
        let specifications: HashMap<&str, &ComponentSpecification> =
            self.classifier.specifications();
        let figure = Arc::new(link_figure(
            &specifications,
            &read.from,
            &read.to,
            &read.steps,
        )?);
        self.stats
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .figures_built += 1;
        self.memo
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, Arc::clone(&figure));
        Ok(figure)
    }

    /// What the hop and latency folds need of an edge: the figure's lower bound in
    /// half-picoseconds and whether it has an unstated part.
    pub fn weight(&self, sig: &LinkFigSig, orientation: Orientation) -> Result<(u64, bool)> {
        let figure = self.figure(sig, orientation)?;
        Ok((figure.lower, !figure.gaps.is_empty()))
    }

    /// The figure as a test sees it.
    pub fn view(
        &self,
        sig: &LinkFigSig,
        orientation: Orientation,
    ) -> Result<crate::verilog_hops::FigureView> {
        Ok(crate::verilog_hops::FigureView::from(
            self.figure(sig, orientation)?.as_ref(),
        ))
    }
}

/// The forwarding figure of each port of a device type: half the forwarding latency of the
/// port's mode (a gap when the port's mode is not decided by its type or states none).
pub struct ForwardingFigures<'c, 'a, 'b> {
    classifier: &'c Classifier<'a, 'b>,
    memo: Mutex<HashMap<(TermKey, u32, String), Arc<Figure>>>,
}

impl<'c, 'a, 'b> ForwardingFigures<'c, 'a, 'b> {
    pub fn new(classifier: &'c Classifier<'a, 'b>) -> Self {
        Self {
            classifier,
            memo: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn figure(&self, end: (TermKey, u32)) -> Arc<Figure> {
        self.figure_with_mode(end, None)
    }

    pub(crate) fn figure_with_mode(
        &self,
        end: (TermKey, u32),
        attached_mode: Option<&str>,
    ) -> Arc<Figure> {
        let (own, selects_mode) = self.classifier.end_key(end);
        let mode = if selects_mode {
            attached_mode.unwrap_or(&own.mode)
        } else {
            &own.mode
        };
        let key = (end.0, end.1, mode.to_owned());
        if let Some(found) = self
            .memo
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
        {
            return Arc::clone(found);
        }
        let (_, figure) = forwarding_figure_of(
            self.classifier.spec(end.0),
            &EndKey {
                specification: &own.specification,
                mode,
            },
        );
        let figure = Arc::new(figure);
        self.memo
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, Arc::clone(&figure));
        figure
    }

    /// The figure's lower bound in half-picoseconds and whether it has an unstated part.
    pub fn weight(&self, end: (TermKey, u32)) -> (u64, bool) {
        let figure = self.figure(end);
        (figure.lower, !figure.gaps.is_empty())
    }

    /// The figure as a test sees it.
    pub fn view(&self, end: (TermKey, u32)) -> crate::verilog_hops::FigureView {
        crate::verilog_hops::FigureView::from(self.figure(end).as_ref())
    }

    /// The forwarding figure after supplying the independently held cable mode.
    pub fn view_with_mode(
        &self,
        end: (TermKey, u32),
        mode: Option<&str>,
    ) -> crate::verilog_hops::FigureView {
        crate::verilog_hops::FigureView::from(self.figure_with_mode(end, mode).as_ref())
    }
}
