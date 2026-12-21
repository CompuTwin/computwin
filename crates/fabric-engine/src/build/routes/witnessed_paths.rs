//! Keep the cable-lane identities witnessed by the physical walk.

use super::{Expander, LocalCell, Placed, Routes};
use crate::build::{
    internal::LocalPin,
    wiring::{LanePath, Step, Structure},
};
use fabric_model::{normalized::TermKey, ConnectionDef};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy)]
struct Lane {
    cable: usize,
    from: LocalPin,
    to: LocalPin,
}

#[derive(Default)]
pub(super) struct PathWitnesses {
    routes: Vec<Vec<Lane>>,
    anchors: HashSet<(usize, LocalPin)>,
}

impl PathWitnesses {
    pub(super) fn record(
        &mut self,
        path: &LanePath,
        cable_id: impl Fn(&[LocalCell]) -> Option<usize>,
    ) {
        let mut route = Vec::with_capacity((path.steps.len() + 1) / 2);
        for step in &path.steps {
            let Step::Segment { cable, from, to } = step else {
                continue;
            };
            let Some(cable) = cable_id(cable) else {
                return;
            };
            route.push(Lane {
                cable,
                from: *from,
                to: *to,
            });
        }
        let Some(anchor) = route
            .iter()
            .map(|lane| (lane.cable, lane.from.min(lane.to)))
            .min()
        else {
            return;
        };
        if self.anchors.insert(anchor) {
            self.routes.push(route);
        }
    }
}

pub(super) struct WitnessedRoutes {
    routes: Vec<Vec<Lane>>,
    ordinals: Vec<usize>,
}

impl WitnessedRoutes {
    pub(super) fn new(paths: PathWitnesses, ordinals: Vec<usize>) -> Self {
        Self {
            routes: paths.routes,
            ordinals,
        }
    }

    pub(super) fn compose(
        &self,
        ex: &Expander<'_>,
        cables: &[Placed],
        routes: &Routes,
        continuity: &BTreeMap<String, String>,
    ) -> Option<anyhow::Result<Vec<ConnectionDef>>> {
        let layouts = LaneLayouts::read(ex, &self.ordinals, cables, &routes.connections)?;
        let selected = self
            .routes
            .iter()
            .map(|route| {
                route
                    .iter()
                    .map(|lane| layouts.placed(*lane))
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()?;
        crate::verilog_panels::compose_witnessed_paths(&routes.connections, continuity, selected)
    }
}

struct LaneLayouts {
    cables: Vec<(usize, TermKey)>,
    maps: HashMap<TermKey, HashMap<(u32, u32), (usize, bool)>>,
}

impl LaneLayouts {
    fn read(
        ex: &Expander<'_>,
        ids: &[usize],
        cables: &[Placed],
        connections: &[ConnectionDef],
    ) -> Option<Self> {
        let mut placed = vec![(0, ex.src.root()); cables.len()];
        let mut maps = HashMap::new();
        let mut offset = 0usize;
        for (cable, &id) in cables.iter().zip(ids) {
            let term = ex.term_of(&cable.chain);
            let data = ex.src.data(term).ok()?;
            let ty = data.cable.as_ref()?;
            if ty.harness.is_some() {
                return None;
            }
            let [a, b] = ty.ends.as_slice() else {
                return None;
            };
            let stop = offset.checked_add(a.pins.len())?;
            if !connections
                .get(offset..stop)?
                .iter()
                .all(|link| link.cable_name.as_deref() == Some(cable.path.as_str()))
            {
                return None;
            }
            placed[id] = (offset, term);
            offset = stop;
            if let std::collections::hash_map::Entry::Vacant(entry) = maps.entry(term) {
                let mut by_pins = HashMap::new();
                for (lane, &from) in a.pins.iter().enumerate() {
                    let to = *b.pins.get(*ty.lane_map.get(lane)?)?;
                    if by_pins.insert((from, to), (lane, false)).is_some()
                        || by_pins.insert((to, from), (lane, true)).is_some()
                    {
                        return None;
                    }
                }
                entry.insert(by_pins);
            }
        }
        (offset == connections.len()).then_some(Self {
            cables: placed,
            maps,
        })
    }

    fn placed(&self, lane: Lane) -> Option<(usize, bool)> {
        let &(base, term) = self.cables.get(lane.cable)?;
        let &(i, flipped) = self.maps.get(&term)?.get(&(lane.from.0, lane.to.0))?;
        Some((base.checked_add(i)?, flipped))
    }
}
