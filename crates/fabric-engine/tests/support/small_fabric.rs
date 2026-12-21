//! A small two-plane leaf and spine fabric written as native Verilog, for the mutations and the
//! random designs of `graph_fabric.rs` (RT-ARCH-814 step 7f).
//!
//! `hosts` servers with two NICs (NIC `k` is on plane `k`), `leaves` leaves and `spines` spines a
//! plane. Host `h` is cabled to leaf `h % leaves` on port `h / leaves` of each plane; leaf `j` to
//! spine `s` on its port `12 + s` and the spine's port `j`; leaf `j` of plane 0 to leaf `j` of
//! plane 1 on port 11 when joined. A cable can be left out, which cuts a leaf off its spines or a
//! NIC off its leaf.
#![allow(dead_code)]

use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Small {
    pub hosts: usize,
    pub leaves: usize,
    pub spines: usize,
    /// Per host and plane: whether the NIC is cabled.
    pub nic: Vec<[bool; 2]>,
    /// Per plane, leaf and spine: whether the uplink is cabled.
    pub up: [Vec<Vec<bool>>; 2],
    pub joined: Vec<usize>,
    pub domains: Domains,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Domains {
    /// One domain per plane: the NICs of that plane.
    Planes,
    /// One domain with every NIC.
    All,
    /// A domain of the first half of the hosts (both NICs) and one of the rest.
    Halves,
    /// One domain of one member for each NIC.
    Singles,
    /// No domain declared: the tool infers them.
    Inferred,
}

/// A deterministic generator (splitmix64).
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    pub fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

impl Small {
    /// A well-formed design: every NIC and every uplink cabled, one domain a plane.
    pub fn complete(hosts: usize, leaves: usize, spines: usize) -> Self {
        Self {
            hosts,
            leaves,
            spines,
            nic: vec![[true; 2]; hosts],
            up: [
                vec![vec![true; spines]; leaves],
                vec![vec![true; spines]; leaves],
            ],
            joined: Vec::new(),
            domains: Domains::Planes,
        }
    }

    pub fn random(seed: u64) -> Self {
        let mut rng = Rng(seed);
        let hosts = 2 + rng.below(7);
        let leaves = 1 + rng.below(3);
        let spines = rng.below(3);
        let mut design = Self::complete(hosts, leaves, spines);
        let miss = [0, 0, 0, 0, 0, 0, 10, 30][rng.below(8)];
        for h in 0..hosts {
            for k in 0..2 {
                design.nic[h][k] = !rng.chance(miss / 3);
            }
        }
        for plane in 0..2 {
            for j in 0..leaves {
                for s in 0..spines {
                    design.up[plane][j][s] = !rng.chance(miss);
                }
            }
        }
        if rng.chance(25) {
            for j in 0..leaves {
                if rng.chance(60) {
                    design.joined.push(j);
                }
            }
        }
        design.domains = match rng.below(10) {
            0 | 1 => Domains::All,
            2 | 3 => Domains::Halves,
            4 | 5 | 6 => Domains::Inferred,
            9 => Domains::Singles,
            _ => Domains::Planes,
        };
        // A domain over both planes needs the planes joined to be reachable.
        if matches!(design.domains, Domains::All | Domains::Halves) && rng.chance(80) {
            design.joined = (0..leaves).collect();
        }
        design
    }

    pub fn verilog(&self) -> String {
        let mut v = String::new();
        v.push_str(
            "(* blackbox, rt_spec = \"fixture.dual-nic-server.v1\" *)\nmodule dual_nic_server(inout wire [1:0] uplink); endmodule\nmodule network;\n",
        );
        for h in 0..self.hosts {
            v.push_str(&format!(
                " wire [1:0] u{h}; dual_nic_server h{h}(.uplink(u{h}));\n"
            ));
        }
        for p in 0..2 {
            for j in 0..self.leaves {
                v.push_str(&format!(
                    " wire [15:0] l{p}_{j}; rt_leaf16 leaf{p}_{j}(.p(l{p}_{j}));\n"
                ));
            }
            for s in 0..self.spines {
                v.push_str(&format!(
                    " wire [15:0] s{p}_{s}; rt_spine16 spine{p}_{s}(.p(s{p}_{s}));\n"
                ));
            }
        }
        let mut cables: Vec<(String, String)> = Vec::new();
        for h in 0..self.hosts {
            for k in 0..2 {
                if self.nic[h][k] {
                    cables.push((
                        format!("u{h}[{k}]"),
                        format!("l{k}_{}[{}]", h % self.leaves, h / self.leaves),
                    ));
                }
            }
        }
        for p in 0..2 {
            for j in 0..self.leaves {
                for s in 0..self.spines {
                    if self.up[p][j][s] {
                        cables.push((format!("l{p}_{j}[{}]", 12 + s), format!("s{p}_{s}[{j}]")));
                    }
                }
            }
        }
        for j in &self.joined {
            cables.push((format!("l0_{j}[11]"), format!("l1_{j}[11]")));
        }
        for (n, (a, b)) in cables.iter().enumerate() {
            v.push_str(&format!(
                " rt_fiber #(.LENGTH_MM(1000)) f{n}(.a({a}),.b({b}));\n"
            ));
        }
        v.push_str("endmodule\nmodule design; network net(); endmodule\n");
        v
    }

    pub fn constraints(&self) -> String {
        let domain = |name: &str, hosts: &[usize], planes: &[usize]| -> String {
            let mut t = format!("create_network_domain {name}\nset m {{}}\n");
            for h in hosts {
                for k in planes {
                    t.push_str(&format!(
                        "lappend m {{*}}[get_pins {{net/h{h}/uplink[{k}]}}]\n"
                    ));
                }
            }
            t.push_str(&format!(
                "set_property RT_REACHABILITY_TERMINALS $m [get_domains {name}]\n"
            ));
            t
        };
        let all: Vec<usize> = (0..self.hosts).collect();
        match self.domains {
            Domains::Planes => format!(
                "{}{}",
                domain("plane0", &all, &[0]),
                domain("plane1", &all, &[1])
            ),
            Domains::All => domain("everything", &all, &[0, 1]),
            Domains::Halves => {
                let half = (self.hosts / 2).max(1);
                let (a, b): (Vec<usize>, Vec<usize>) = all.iter().partition(|h| **h < half);
                format!(
                    "{}{}",
                    domain("low", &a, &[0, 1]),
                    domain("high", &b, &[0, 1])
                )
            }
            Domains::Singles => (0..self.hosts)
                .flat_map(|h| (0..2).map(move |k| (h, k)))
                .map(|(h, k)| domain(&format!("s{h}_{k}"), &[h], &[k]))
                .collect(),
            Domains::Inferred => "# no domain\n".to_owned(),
        }
    }

    /// Stage the design three levels below a directory that links the repository's libraries
    /// (`root` is the repository root); returns the directory that holds `design.v`.
    pub fn stage(&self, root: &std::path::Path) -> (tempfile::TempDir, PathBuf) {
        let base = tempfile::tempdir().unwrap();
        for linked in ["libraries", "specifications"] {
            std::os::unix::fs::symlink(root.join(linked), base.path().join(linked)).unwrap();
        }
        let dir = base.path().join("a/b/design");
        std::fs::create_dir_all(&dir).unwrap();
        let source = root.join("tests/fixtures/verilog/warning-disclosures");
        std::fs::copy(source.join("devices.json"), dir.join("devices.json")).unwrap();
        std::fs::write(dir.join("design.v"), self.verilog()).unwrap();
        std::fs::write(dir.join("constraints.tcl"), self.constraints()).unwrap();
        std::fs::write(
            dir.join("design.json"),
            r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],
"library_dirs":["../../../libraries/devices"],
"specifications":["../../../specifications/illustrative.json","devices.json"],
"constraints":["constraints.tcl"],"parameters":{},"parameter_domains":{},"objectives":[]}"#,
        )
        .unwrap();
        (base, dir)
    }
}
