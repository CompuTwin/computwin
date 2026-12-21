//! What the latency fold reads of a composite switch (RT-ARCH-1003, RT-ARCH-1007): a switch of
//! two or more chips that forward, joined by internal links (`hop_runs::Composite` has the chips
//! and which are joined). In the flat hop graph a tray port reaches its chip through an internal
//! edge, and a chip's link port reaches the chip's net through a forwarding edge, so a path adds a
//! `Device` step only on entering a chip from a link side, never from a tray port:
//!
//! * a tray port chain (terminal to chip) adds `[InternalLink]` after the cable steps, and
//!   `[InternalLink]` before them going out; the anchor chip adds no `Device`;
//! * the internal link between two chips is one chain between their hubs, the same both ways but
//!   for the chip it enters: `[InternalLink, Device(link), InternalLink, Device(far chip)]`.
//!
//! The weights and the unstated figures are those of the edges the chain walks: the internal edges
//! (a latency the specification does not state), the forwarding edges of the near chip's link
//! port, of the link's two ports and of the far chip's link port.
use super::figures::ForwardingFigures;
use super::hop_runs::composite_of;
use super::internal::TermPhysicalTopology;
use super::path_classes::Classifier;
use super::wiring::WireSource;
use super::{BuildCx, Fact, LocalCell};
use anyhow::{bail, Context, Result};
use fabric_model::latency::{LatencyStep, LatencyStepKind};
use fabric_model::normalized::TermKey;
use fabric_verilog::specification::ComponentKind;
use std::sync::Arc;

/// The component and term the internal edges of a model leave unstated.
pub const INTERNAL_GAP: (&str, &str) = ("<link inside a modelled device>", "internal_latency");

/// The step an internal edge adds to a path.
pub fn internal_step() -> LatencyStep {
    LatencyStep {
        kind: LatencyStepKind::InternalLink,
        specification: INTERNAL_GAP.0.to_owned(),
    }
}

/// One internal link between two chips of a composite switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipLink {
    /// The chip sites, `lo <= hi`.
    pub lo: u32,
    pub hi: u32,
    /// The component ids of the link and of the chips it joins, in the order of the sites.
    pub link: String,
    pub chips: [String; 2],
    /// The two ports of the link (the internal edges leave from them).
    pub ports: [String; 2],
    /// What a walk from either chip to the other weighs (the stated figures of the edges).
    pub weight: u64,
    /// The unstated figures on those edges, by `(component, term)`.
    pub gaps: Vec<(String, String)>,
    /// The forwarding figures that are unstated, per device: the chip at `lo` and at `hi`, the link.
    pub chip_gaps: [Vec<(String, String)>; 2],
    pub link_gaps: Vec<(String, String)>,
    /// The steps walking `lo` to `hi` and `hi` to `lo`.
    pub fwd: Vec<LatencyStep>,
    pub rev: Vec<LatencyStep>,
    /// The chip terminals each link port meets, and the ends (term, pin) whose forwarding
    /// figures are on the edges: the two chip ports, the two link ports.
    pub chip_ports: [String; 2],
    pub chip_ends: [(TermKey, u32); 2],
    pub link_ends: [(TermKey, u32); 2],
}

/// A composite switch term's facts for the latency fold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompositeSteps {
    /// The chip ids, in the order of their sites.
    pub chips: Vec<String>,
    /// The terminal ids of the switch bound to each chip, by chip site.
    pub ports: Vec<Vec<String>>,
    pub links: Vec<ChipLink>,
    /// The term of each chip, by site.
    pub chip_terms: Vec<TermKey>,
}

impl CompositeSteps {
    pub(super) fn links_between(&self, lo: u32, hi: u32) -> &[ChipLink] {
        let start = self
            .links
            .partition_point(|link| (link.lo, link.hi) < (lo, hi));
        let end = self
            .links
            .partition_point(|link| (link.lo, link.hi) <= (lo, hi));
        &self.links[start..end]
    }
}

/// The composite facts of a device term; `None` when it is no composite switch.
pub fn composite_steps(cx: &BuildCx<'_>, term: TermKey) -> Result<Option<Arc<CompositeSteps>>> {
    Ok((*cx.get::<CompositeStepsOf>(term)?).clone())
}

/// `CompositeStepsOf` (key: block type): `None` when the term is not a composite switch.
pub struct CompositeStepsOf;

impl Fact for CompositeStepsOf {
    type Key = TermKey;
    type Value = Option<Arc<CompositeSteps>>;
    const NAME: &'static str = "CompositeStepsOf";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Option<Arc<CompositeSteps>>> {
        let Some(composite) = composite_of(cx, term)? else {
            return Ok(None);
        };
        if cx.kind(term)? != Some(ComponentKind::Switch) {
            return Ok(None);
        }
        let topology = cx.get::<TermPhysicalTopology>(term)?;
        let instance = topology
            .as_ref()
            .as_ref()
            .context("a composite switch owns its topology")?
            .instance();
        let classifier = Classifier::new(cx)?;
        let figures = ForwardingFigures::new(&classifier);
        // The term of a component of the tray, by its id (a cell of the tray).
        let ids = cx.ids();
        let paths = ids.paths(term);
        let cell_term = |id: &str| -> Option<TermKey> {
            (0..ids.block(term).cells.len())
                .find(|c| paths.render(LocalCell(*c as u32)) == id)
                .map(|c| ids.child(term, LocalCell(c as u32)))
        };
        // The forwarding figure of the edge at port `port` of component `id`.
        let end_of = |id: &str, port: &str| -> Result<(TermKey, u32)> {
            let child = cell_term(id).with_context(|| format!("{id} is no cell of the tray"))?;
            let pin = classifier
                .spec(child)
                .and_then(|s| s.terminals.iter().position(|t| t.id == port))
                .with_context(|| format!("{id} has no terminal {port}"))?;
            Ok((child, pin as u32))
        };
        let forwarding = |id: &str, port: &str| -> Result<(u64, Vec<(String, String)>)> {
            let figure = figures.figure(end_of(id, port)?);
            let gaps = figure
                .gaps
                .iter()
                .map(|g| (g.component.clone(), g.term.to_owned()))
                .collect();
            Ok((figure.lower, gaps))
        };
        let spec_of = |id: &str| -> String {
            cell_term(id)
                .and_then(|child| classifier.spec(child))
                .map_or(crate::verilog_optical::UNBOUND, |s| s.id.as_str())
                .to_owned()
        };
        let site_of = |id: &str| {
            composite
                .chips
                .iter()
                .position(|c| c == id)
                .map(|i| i as u32)
        };

        let mut out = CompositeSteps {
            chips: composite.chips.clone(),
            ports: vec![Vec::new(); composite.chips.len()],
            links: Vec::new(),
            chip_terms: composite
                .chips
                .iter()
                .map(|c| cell_term(c).with_context(|| format!("{c} is no cell of the tray")))
                .collect::<Result<_>>()?,
        };
        for (port, site) in &composite.port_site {
            out.ports[*site as usize].push(port.clone());
        }
        for ports in &mut out.ports {
            ports.sort();
        }
        use fabric_model::internal_topology::ComponentKind as PhysicalKind;
        for link in instance
            .topology
            .components
            .iter()
            .filter(|row| row.kind == PhysicalKind::InternalLink)
        {
            let id = link.id.as_str();
            // The chip port each of the link's ports meets.
            let mut ends = Vec::new();
            for row in &instance.topology.links {
                for (mine, theirs) in [(&row.from, &row.to), (&row.to, &row.from)] {
                    if mine.component == id {
                        let (Some(my_port), Some(chip_port)) =
                            (mine.port.as_ref(), theirs.port.as_ref())
                        else {
                            continue;
                        };
                        ends.push((my_port, &theirs.component, chip_port));
                    }
                }
            }
            let [first, second] = &ends[..] else {
                bail!("the internal link {id} does not meet two chips");
            };
            let (a, b) = (
                site_of(&first.1).context("a link end is no chip")?,
                site_of(&second.1).context("a link end is no chip")?,
            );
            // The two ends in the order of the chip sites.
            let (lo_end, hi_end) = if a <= b {
                (first, second)
            } else {
                (second, first)
            };
            let (lo, hi) = (a.min(b), a.max(b));
            let mut weight = 0u64;
            let mut gaps: Vec<(String, String)> =
                vec![(INTERNAL_GAP.0.to_owned(), INTERNAL_GAP.1.to_owned())];
            let mut chip_gaps: [Vec<(String, String)>; 2] = Default::default();
            let mut link_gaps: Vec<(String, String)> = Vec::new();
            for (slot, end) in [lo_end, hi_end].into_iter().enumerate() {
                let (lower, g) = forwarding(&end.1, &end.2)?;
                weight += lower;
                gaps.extend(g.iter().cloned());
                chip_gaps[slot] = g;
                let (lower, g) = forwarding(id, &end.0)?;
                weight += lower;
                gaps.extend(g.iter().cloned());
                link_gaps.extend(g);
            }
            gaps.sort();
            gaps.dedup();
            link_gaps.sort();
            link_gaps.dedup();
            let walk = |far: &str| {
                vec![
                    internal_step(),
                    LatencyStep {
                        kind: LatencyStepKind::Device,
                        specification: spec_of(id),
                    },
                    internal_step(),
                    LatencyStep {
                        kind: LatencyStepKind::Device,
                        specification: spec_of(far),
                    },
                ]
            };
            out.links.push(ChipLink {
                lo,
                hi,
                link: id.to_owned(),
                chips: [lo_end.1.clone(), hi_end.1.clone()],
                ports: [lo_end.0.clone(), hi_end.0.clone()],
                weight,
                gaps,
                chip_gaps,
                link_gaps,
                fwd: walk(&hi_end.1),
                rev: walk(&lo_end.1),
                chip_ports: [lo_end.2.clone(), hi_end.2.clone()],
                chip_ends: [end_of(&lo_end.1, &lo_end.2)?, end_of(&hi_end.1, &hi_end.2)?],
                link_ends: [end_of(id, &lo_end.0)?, end_of(id, &hi_end.0)?],
            });
        }
        out.links.sort_by_key(|l| (l.lo, l.hi));
        Ok(Some(Arc::new(out)))
    }
}
