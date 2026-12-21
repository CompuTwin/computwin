//! Exact NVL72 GPU-to-NVSwitch-ASIC incidence for source-bound product profiles
//! (RT-ARCH-119).
//!
//! Tray, ASIC and GPU identity come only from typed chip bindings
//! (`FabricDef::nvlink_projection`), bound component specification identities,
//! the persisted hierarchy and rack-scoped logical links. Port names, lane
//! ordinals, array positions and path spelling never assign an ASIC.
//!
//! The profile constants are closed, product-generation-bound source facts.
//! Packaging facts that no pinned source establishes stay typed `Unknown`; the
//! GB200 rear-cartridge count is never transferred to GB300.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, ensure, Context, Result};
use fabric_model::{schema::NodeKind, FabricDef, GraphHierarchyIndex};

/// One pinned publication locator supporting a profile fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nvl72SourceFact {
    pub source_url: &'static str,
    pub locator: &'static str,
    pub supports: &'static str,
}

/// A packaging/length fact that is either sourced or explicitly unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nvl72PackagingFact {
    Sourced {
        value: u64,
        unit: &'static str,
        source: Nvl72SourceFact,
    },
    Unknown {
        reason: &'static str,
    },
}

/// Closed source-bound NVL72 incidence profile for one product generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nvl72AsicProfile {
    pub product: &'static str,
    /// Exact bound GPU package specification required for every GPU owner.
    pub gpu_specification: &'static str,
    /// Exact bound NVSwitch ASIC specification required for every ASIC owner.
    pub asic_specification: &'static str,
    pub switch_trays_per_rack: u64,
    pub asics_per_tray: u64,
    pub gpus_per_rack: u64,
    pub gpus_per_compute_tray: u64,
    /// Links between each GPU and each in-rack ASIC.
    pub links_per_gpu_asic_pair: u64,
    pub sources: &'static [Nvl72SourceFact],
    pub rear_cartridges: Nvl72PackagingFact,
    pub replaceable_assembly_terminal_map: Nvl72PackagingFact,
    pub internal_link_length: Nvl72PackagingFact,
}

impl Nvl72AsicProfile {
    pub const fn asics_per_rack(&self) -> u64 {
        self.switch_trays_per_rack * self.asics_per_tray
    }
    pub const fn links_per_gpu(&self) -> u64 {
        self.asics_per_rack() * self.links_per_gpu_asic_pair
    }
    pub const fn links_per_asic(&self) -> u64 {
        self.gpus_per_rack * self.links_per_gpu_asic_pair
    }
    pub const fn links_per_rack(&self) -> u64 {
        self.gpus_per_rack * self.links_per_gpu()
    }
}

const DGX_HARDWARE: &str = "https://docs.nvidia.com/dgx/dgxgb200-user-guide/hardware.html";
const GB200_BLOG: &str = "https://developer.nvidia.com/blog/nvidia-gb200-nvl72-delivers-trillion-parameter-llm-training-and-real-time-inference/";
const GB200_OCP: &str = "https://developer.nvidia.com/blog/?p=90182";
const GB300_RA: &str = "https://docs.nvidia.com/enterprise-reference-architectures/nvl72-ai-factory-with-gb300-nvl72-dual-plane-networking-architecture.pdf";
const GB300_COMPONENTS: &str = "https://docs.nvidia.com/enterprise-reference-architectures/nvl72-ai-factory/latest/components.html#nvidia-nvlink-switch-tray";

const NO_TERMINAL_MAP: &str =
    "No pinned source maps link terminations to independently replaceable assemblies";
const NO_LENGTH: &str =
    "No pinned source establishes an internal NVLink segment length; 0.3 m is a configured assumption";

pub const GB200_NVL72: Nvl72AsicProfile = Nvl72AsicProfile {
    product: "GB200 NVL72",
    gpu_specification: "nvidia.gb200.gpu.v1",
    asic_specification: "nvidia.gb200.nvswitch.v1",
    switch_trays_per_rack: 9,
    asics_per_tray: 2,
    gpus_per_rack: 72,
    gpus_per_compute_tray: 4,
    links_per_gpu_asic_pair: 1,
    sources: &[
        Nvl72SourceFact {
            source_url: DGX_HARDWARE,
            locator: "Rack Configuration; NVLink Switch Trays",
            supports:
                "9 switch trays, 2 NVSwitch ASICs of 72 ports per tray, 4 GPUs per compute tray",
        },
        Nvl72SourceFact {
            source_url: GB200_BLOG,
            locator: "Fifth-generation NVLink and NVLink Switch System",
            supports: "72 GPUs with 18 NVLink ports each; 144 NVLink ports per switch tray",
        },
    ],
    rear_cartridges: Nvl72PackagingFact::Sourced {
        value: 4,
        unit: "count",
        source: Nvl72SourceFact {
            source_url: GB200_OCP,
            locator: "NVLink cartridges",
            supports: "four vertically mounted rear NVLink cartridges (GB200 only)",
        },
    },
    replaceable_assembly_terminal_map: Nvl72PackagingFact::Unknown {
        reason: NO_TERMINAL_MAP,
    },
    internal_link_length: Nvl72PackagingFact::Unknown { reason: NO_LENGTH },
};

pub const GB300_NVL72: Nvl72AsicProfile = Nvl72AsicProfile {
    product: "GB300 NVL72",
    gpu_specification: "nvidia.gb300.gpu.v1",
    asic_specification: "nvidia.gb300.nvswitch.v1",
    switch_trays_per_rack: 9,
    asics_per_tray: 2,
    gpus_per_rack: 72,
    gpus_per_compute_tray: 4,
    links_per_gpu_asic_pair: 1,
    sources: &[
        Nvl72SourceFact {
            source_url: GB300_RA,
            locator: "PDF file page 11 / printed page 10",
            supports: "9 NVLink switch trays, 2 NVSwitch ASICs per tray, 18 links per GPU, one to each in-rack NVSwitch",
        },
        Nvl72SourceFact {
            source_url: GB300_COMPONENTS,
            locator: "NVIDIA NVLink Switch Tray",
            supports: "same tray, ASIC and per-GPU link discovery facts",
        },
    ],
    rear_cartridges: Nvl72PackagingFact::Unknown {
        reason: "No pinned GB300 source states cartridge quantity; the GB200 OCP fact is not transferred",
    },
    replaceable_assembly_terminal_map: Nvl72PackagingFact::Unknown {
        reason: NO_TERMINAL_MAP,
    },
    internal_link_length: Nvl72PackagingFact::Unknown { reason: NO_LENGTH },
};

/// Exact per-rack populations witnessed by [`validate_nvl72_asic_incidence`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nvl72RackIncidence {
    pub rack: String,
    pub compute_trays: u64,
    pub switch_trays: u64,
    pub asics: u64,
    pub gpus: u64,
    pub links: u64,
    pub gpu_terminations: u64,
    pub switch_terminations: u64,
    /// Distinct switch-side termination counts across this rack's trays.
    pub switch_terminations_per_tray: BTreeSet<u64>,
    /// Distinct GPU-side termination counts across this rack's compute trays.
    pub gpu_terminations_per_compute_tray: BTreeSet<u64>,
}

#[derive(Default)]
struct RackWitness<'a> {
    /// tray envelope -> ASIC chip owners
    trays: BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// compute envelope -> GPU chip owners
    computes: BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// chip owner -> its exported NVLink terminations
    asic_ports: BTreeMap<&'a str, BTreeSet<&'a str>>,
    gpu_ports: BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// (GPU, ASIC) -> link count
    pairs: BTreeMap<(&'a str, &'a str), u64>,
    links: u64,
}

fn as_u64(value: usize) -> u64 {
    u64::try_from(value).expect("usize fits u64")
}

/// Prove that every rack holding these NVLink owners is one exact NVL72 domain
/// of `profile`: typed trays and ASICs, one link between every GPU and every
/// in-rack ASIC, and every termination used exactly once.
pub fn validate_nvl72_asic_incidence(
    fabric: &FabricDef,
    profile: &Nvl72AsicProfile,
) -> Result<Vec<Nvl72RackIncidence>> {
    let projection = fabric.nvlink_projection().map_err(anyhow::Error::msg)?;
    let view = fabric
        .internal_topology
        .as_ref()
        .context("NVL72 incidence requires typed internal topology")?;
    // Either endpoint on a declared NVLink terminal makes a physical row part
    // of the NVLink domain, whatever its medium.
    let nvlink = fabric.nvlink_port_paths();
    if let Some(row) = fabric
        .connections
        .iter()
        .find(|c| nvlink.contains(c.src_path.as_str()) || nvlink.contains(c.dst_path.as_str()))
    {
        bail!(
            "physical connection '{}' -> '{}' ends on an NVLink terminal; the {} profile carries NVLink only as internal_topology logical links",
            row.src_path,
            row.dst_path,
            profile.product
        );
    }
    let mut specifications = BTreeMap::new();
    for instance in &view.instances {
        for component in &instance.topology.components {
            specifications.insert(
                fabric_model::internal_graph::component_path(&instance.owner_path, &component.id),
                component.specification_id.as_deref(),
            );
        }
    }
    // The checked index rejects duplicate rows, unknown parents and parent
    // cycles once (RT-ARCH-764), so the rack walk below is finite.
    let hierarchy =
        GraphHierarchyIndex::build(&fabric.graph_hierarchy).map_err(anyhow::Error::msg)?;
    let rack_of = |path: &str| -> Result<&str> {
        let node = hierarchy.node(path).map_err(anyhow::Error::msg)?;
        if node.kind == NodeKind::Rack {
            return Ok(node.path.as_str());
        }
        Ok(hierarchy
            .ancestor(path, NodeKind::Rack)
            .map_err(anyhow::Error::msg)?
            .with_context(|| format!("{path} has no rack ancestor"))?
            .path
            .as_str())
    };

    // Device-level forwarding hides chip ownership; report it before any
    // specification mismatch so the missing typed identity is the diagnostic.
    if let Some((port, owner)) = projection.ports.iter().find(|(_, o)| o.component.is_none()) {
        bail!(
            "NVLink envelope {} forwards {port} at device level; its {} owners are not typed",
            owner.envelope,
            if owner.kind == NodeKind::Gpu {
                "GPU"
            } else {
                "ASIC"
            }
        );
    }
    let mut racks = BTreeMap::<&str, RackWitness>::new();
    let mut asic_envelope = BTreeMap::<&str, &str>::new();
    for (port, owner) in &projection.ports {
        let expected = match owner.kind {
            NodeKind::Gpu => profile.gpu_specification,
            NodeKind::NvSwitch => profile.asic_specification,
            ref other => bail!("NVLink termination {port} has non-NVL72 owner kind {other:?}"),
        };
        let specification = specifications
            .get(&owner.path)
            .copied()
            .flatten()
            .with_context(|| format!("chip owner {} has no bound specification", owner.path))?;
        ensure!(
            specification == expected,
            "chip owner {} binds specification {specification}, {} requires {expected}",
            owner.path,
            profile.product
        );
        let node = hierarchy
            .node(&owner.path)
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("chip owner {} has no hierarchy node", owner.path))?;
        ensure!(
            node.parent_path.as_deref() == Some(owner.envelope.as_str()) && node.kind == owner.kind,
            "chip owner {} is not a typed {:?} child of {}",
            owner.path,
            owner.kind,
            owner.envelope
        );
        let rack = racks.entry(rack_of(&owner.envelope)?).or_default();
        if owner.kind == NodeKind::NvSwitch {
            if let Some(previous) = asic_envelope.insert(&owner.path, &owner.envelope) {
                ensure!(
                    previous == owner.envelope,
                    "duplicate ASIC identity {} in {previous} and {}",
                    owner.path,
                    owner.envelope
                );
            }
            rack.trays
                .entry(&owner.envelope)
                .or_default()
                .insert(&owner.path);
            rack.asic_ports.entry(&owner.path).or_default().insert(port);
        } else {
            rack.computes
                .entry(&owner.envelope)
                .or_default()
                .insert(&owner.path);
            rack.gpu_ports.entry(&owner.path).or_default().insert(port);
        }
    }
    ensure!(!racks.is_empty(), "no typed NVL72 NVLink owners");

    let mut used = BTreeSet::new();
    for link in &view.logical_links {
        if link.mode.protocol != "nvlink" {
            continue;
        }
        for port in [&link.from_port, &link.to_port] {
            ensure!(
                used.insert(*port),
                "NVLink termination {port} terminates more than one link"
            );
        }
        let a = projection
            .ports
            .get(link.from_port.as_cow().as_ref())
            .with_context(|| format!("{} endpoint has no typed chip owner", link.id))?;
        let b = projection
            .ports
            .get(link.to_port.as_cow().as_ref())
            .with_context(|| format!("{} endpoint has no typed chip owner", link.id))?;
        let (gpu, asic) = match (&a.kind, &b.kind) {
            (NodeKind::Gpu, NodeKind::NvSwitch) => (a, b),
            (NodeKind::NvSwitch, NodeKind::Gpu) => (b, a),
            _ => bail!("{} must join one GPU to one NVSwitch ASIC", link.id),
        };
        let rack = rack_of(&gpu.envelope)?;
        ensure!(
            rack == rack_of(&asic.envelope)? && rack == link.owner_path,
            "{} crosses its rack owner {}",
            link.id,
            link.owner_path
        );
        let witness = racks.get_mut(rack).context("link rack has no owners")?;
        witness.links += 1;
        *witness
            .pairs
            .entry((gpu.path.as_str(), asic.path.as_str()))
            .or_default() += 1;
    }

    let mut summary = Vec::with_capacity(racks.len());
    for (rack, witness) in &racks {
        ensure!(
            as_u64(witness.trays.len()) == profile.switch_trays_per_rack,
            "rack {rack} has {} NVLink switch trays, {} requires {}",
            witness.trays.len(),
            profile.product,
            profile.switch_trays_per_rack
        );
        for (tray, asics) in &witness.trays {
            ensure!(
                as_u64(asics.len()) == profile.asics_per_tray,
                "switch tray {tray} contains {} typed ASICs, {} requires {}",
                asics.len(),
                profile.product,
                profile.asics_per_tray
            );
        }
        let gpus: BTreeSet<&str> = witness.computes.values().flatten().copied().collect();
        ensure!(
            as_u64(gpus.len()) == profile.gpus_per_rack,
            "rack {rack} has {} GPUs, {} requires {}",
            gpus.len(),
            profile.product,
            profile.gpus_per_rack
        );
        for (compute, owners) in &witness.computes {
            ensure!(
                as_u64(owners.len()) == profile.gpus_per_compute_tray,
                "compute tray {compute} has {} GPUs, {} requires {}",
                owners.len(),
                profile.product,
                profile.gpus_per_compute_tray
            );
        }
        for (asic, ports) in &witness.asic_ports {
            ensure!(
                as_u64(ports.len()) == profile.links_per_asic(),
                "ASIC {asic} exports {} NVLink terminations, {} requires {}",
                ports.len(),
                profile.product,
                profile.links_per_asic()
            );
        }
        for (gpu, ports) in &witness.gpu_ports {
            ensure!(
                as_u64(ports.len()) == profile.links_per_gpu(),
                "GPU {gpu} exports {} NVLink terminations, {} requires {}",
                ports.len(),
                profile.product,
                profile.links_per_gpu()
            );
        }
        for gpu in &gpus {
            for asic in witness.asic_ports.keys() {
                let count = witness.pairs.get(&(*gpu, *asic)).copied().unwrap_or(0);
                ensure!(
                    count == profile.links_per_gpu_asic_pair,
                    "GPU {gpu} has {count} links to ASIC {asic}, {} requires {}",
                    profile.product,
                    profile.links_per_gpu_asic_pair
                );
            }
        }
        for port in witness
            .gpu_ports
            .values()
            .chain(witness.asic_ports.values())
            .flatten()
        {
            ensure!(
                used.contains(&(*port).into()),
                "NVLink termination {port} has no link"
            );
        }
        ensure!(
            witness.links == profile.links_per_rack(),
            "rack {rack} has {} NVLinks, {} requires {}",
            witness.links,
            profile.product,
            profile.links_per_rack()
        );
        let per_compute = witness
            .computes
            .values()
            .map(|owners| {
                owners
                    .iter()
                    .map(|g| as_u64(witness.gpu_ports[g].len()))
                    .sum()
            })
            .collect();
        let per_tray = witness
            .trays
            .values()
            .map(|asics| {
                asics
                    .iter()
                    .map(|a| as_u64(witness.asic_ports[a].len()))
                    .sum()
            })
            .collect();
        summary.push(Nvl72RackIncidence {
            rack: (*rack).to_owned(),
            compute_trays: as_u64(witness.computes.len()),
            switch_trays: as_u64(witness.trays.len()),
            asics: as_u64(witness.asic_ports.len()),
            gpus: as_u64(gpus.len()),
            links: witness.links,
            gpu_terminations: witness.gpu_ports.values().map(|p| as_u64(p.len())).sum(),
            switch_terminations: witness.asic_ports.values().map(|p| as_u64(p.len())).sum(),
            switch_terminations_per_tray: per_tray,
            gpu_terminations_per_compute_tray: per_compute,
        });
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_derive_the_source_link_equation() {
        for profile in [GB200_NVL72, GB300_NVL72] {
            assert_eq!(profile.asics_per_rack(), 18);
            assert_eq!(profile.links_per_gpu(), 18);
            assert_eq!(profile.links_per_asic(), 72);
            assert_eq!(profile.links_per_rack(), 1296);
            assert_eq!(profile.switch_trays_per_rack * 144, 1296);
            assert!(!profile.sources.is_empty());
            assert!(matches!(
                profile.internal_link_length,
                Nvl72PackagingFact::Unknown { .. }
            ));
            assert!(matches!(
                profile.replaceable_assembly_terminal_map,
                Nvl72PackagingFact::Unknown { .. }
            ));
        }
        // The GB200 cartridge publication is product-bound.
        assert!(matches!(
            GB200_NVL72.rear_cartridges,
            Nvl72PackagingFact::Sourced { value: 4, .. }
        ));
        assert!(matches!(
            GB300_NVL72.rear_cartridges,
            Nvl72PackagingFact::Unknown { .. }
        ));
        for source in GB300_NVL72.sources {
            assert!(
                !source.source_url.contains("dgxgb200") && !source.source_url.contains("gb200")
            );
        }
    }
}
