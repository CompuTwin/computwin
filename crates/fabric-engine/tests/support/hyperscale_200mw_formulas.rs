//! The formulas of the named-200MW halls (RT-ARCH-814 step 7c): the authored dimensions `Hs` and
//! the expected wiring, written as functions of them, shared by the flat oracle
//! (`verilog_hyperscale_source.rs`) and the term oracle (`hyperscale_200mw_source_terms.rs`).
//! Include with `#[path = "support/hyperscale_200mw_formulas.rs"] mod formulas;` after
//! `include!("support/wired_design.rs")`, which holds `Expected`, `Endpoint`, `Cable`, `End` and
//! `arrival_ports` (shared with the other wired-design tests).
#![allow(dead_code, private_interfaces)]
use super::*;

/// A named hall: its project and the authored dimensions.
#[derive(Clone, Copy, Debug)]
pub struct Hs {
    pub project: &'static str,
    pub nics: usize,
    pub rows: usize,
    pub racks: usize,
    pub leaf_racks: usize,
    pub spines: usize,
    pub trunk_mm: u64,
    pub uplink_mm: u64,
    /// The authored rack unit of the endpoint panel; the standard structure original leaves it
    /// unknown.
    pub panel_u: Option<u32>,
    /// Whether the plane scopes carry their authored plane ordinals; the structure originals keep
    /// the plane identity unknown.
    pub plane_ordinals: bool,
}

pub const UPLINKS: usize = 30;
pub const TRAYS: usize = 8;
pub const GPUS: usize = 72;
pub const LINKS_PER_GPU: usize = 8;

pub const MW200_INTENT: Hs = Hs {
    project: "hyperscale-200mw",
    nics: 2,
    rows: 8,
    racks: 22,
    leaf_racks: 6,
    spines: 48,
    trunk_mm: 3000,
    uplink_mm: 50000,
    panel_u: Some(32),
    plane_ordinals: true,
};
pub const MW200_STRUCTURE: Hs = Hs {
    project: "hyperscale-200mw-structure",
    panel_u: None,
    plane_ordinals: false,
    ..MW200_INTENT
};
pub const PLANAR_INTENT: Hs = Hs {
    project: "hyperscale-200mw-planar",
    nics: 4,
    panel_u: Some(1),
    ..MW200_INTENT
};
pub const PLANAR_STRUCTURE: Hs = Hs {
    project: "hyperscale-200mw-planar-structure",
    nics: 4,
    panel_u: Some(1),
    plane_ordinals: false,
    ..MW200_INTENT
};

/// Decimal-text order: 10 sorts before 2.
pub fn less(a: usize, b: usize) -> bool {
    a.to_string() < b.to_string()
}

impl Hs {
    pub fn ordinals(&self) -> usize {
        self.racks * TRAYS
    }
    pub fn rack(&self, r: usize, k: usize) -> String {
        format!("DC/HALL/rows[{r}]/row/racks[{k}]/unit")
    }
    pub fn computer(&self, r: usize, k: usize, t: usize) -> String {
        format!("{}/computers[{t}]/unit", self.rack(r, k))
    }
    pub fn tray(&self, r: usize, k: usize, s: usize) -> String {
        format!("{}/trays[{s}]/unit", self.rack(r, k))
    }
    pub fn leaf_rack(&self, r: usize, p: usize, l: usize) -> String {
        format!("DC/HALL/rows[{r}]/row/leaf_planes[{p}]/plane/leaf_racks[{l}]/unit")
    }
    pub fn spine_rack(&self, p: usize, s: usize) -> String {
        format!("DC/HALL/planes[{p}]/plane/spine_row/racks[{s}]/unit")
    }
    /// How far the compute panel rotates rack `k`'s eight faces (decimal-text rank of its ordinals).
    pub fn rotation(&self, k: usize) -> usize {
        (k * 8..k * 8 + 8).filter(|x| less(*x, k * 8)).count()
    }
    /// Decimal-text rank of ordinal `o` among the ordinals `l, l+leaf_racks, ...` of leaf rack `l`.
    pub fn rank(&self, o: usize, l: usize) -> usize {
        (l..self.ordinals())
            .step_by(self.leaf_racks)
            .filter(|x| less(*x, o))
            .count()
    }
    pub fn computes(&self) -> usize {
        self.rows * self.racks * TRAYS
    }
    pub fn expected(&self) -> Expected {
        let (mut endpoints, mut direct) = (Vec::new(), Vec::new());
        let mut domains = vec![BTreeSet::new(); self.nics];
        for r in 0..self.rows {
            for k in 0..self.racks {
                for t in 0..TRAYS {
                    let o = k * TRAYS + t;
                    let l = o % self.leaf_racks;
                    for p in 0..self.nics {
                        let nic = format!("{}/nic{p}", self.computer(r, k, t));
                        domains[p].insert(nic.clone());
                        endpoints.push(Endpoint {
                            nic,
                            to: End::Port(format!(
                                "{}/leaf/p{}",
                                self.leaf_rack(r, p, l),
                                o / self.leaf_racks
                            )),
                            segments: [1000, self.trunk_mm, 1000],
                            compute_face: Some((
                                format!("{}/panel", self.rack(r, k)),
                                p * 8 + (t + self.rotation(k)) % 8,
                            )),
                            switch_face: Some((
                                format!("{}/panel", self.leaf_rack(r, p, l)),
                                self.rank(o, l),
                            )),
                        });
                    }
                }
            }
        }
        let spine_ports = arrival_ports(self.rows * self.leaf_racks, UPLINKS, self.spines);
        for p in 0..self.nics {
            for g in 0..self.rows * self.leaf_racks {
                for u in 0..UPLINKS {
                    direct.push(Cable {
                        key: format!(
                            "{}/leaf/p{}",
                            self.leaf_rack(g / self.leaf_racks, p, g % self.leaf_racks),
                            32 + u
                        ),
                        end: End::Port(format!(
                            "{}/spine/p{}",
                            self.spine_rack(p, (g + u) % self.spines),
                            spine_ports[g][u]
                        )),
                        mm: self.uplink_mm,
                    });
                }
            }
        }
        let compute_racks = self.rows * self.racks;
        let leaves = self.rows * self.nics * self.leaf_racks;
        let spines = self.nics * self.spines;
        let sample: BTreeSet<String> = [
            (0, 0, 0),
            (0, self.racks - 1, TRAYS - 1),
            (self.rows - 1, 0, 3),
            (self.rows - 1, self.racks - 1, 0),
            (self.rows / 2, self.racks / 2, 5),
        ]
        .into_iter()
        .flat_map(|(r, k, t)| (0..self.nics).map(move |p| (r, k, t, p)))
        .map(|(r, k, t, p)| format!("{}/nic{p}", self.computer(r, k, t)))
        .collect();
        Expected {
            direct,
            endpoints,
            computes: self.computes(),
            switches: leaves + spines + compute_racks * TRAYS,
            racks: compute_racks + leaves + spines,
            panels: compute_racks + leaves,
            radix: vec![("leaf", 64), ("spine", 32), ("nvlink", 576)],
            transceivers: false,
            domains,
            sample: sample.into_iter().collect(),
        }
    }
}
