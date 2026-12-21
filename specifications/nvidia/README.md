# NVL72 component inventory

`nvl72.json` supplies product-specific GB200 and GB300 component specifications.
`libraries/devices/nvidia_nvl72.v` exposes their typed interfaces with ordinary
Verilog modules and generate loops. Load the JSON as a project specification and
the Verilog file as a source or device library. These are inventory building
blocks for the native NVL72 migration. The
[GB200 rack](../../examples/designs/nvl72-gb200/README.md) and
[two GB300 racks](../../examples/designs/nvl72-gb300-two-racks/README.md) combine
them with a separately authored illustrative logical topology. The inventory
catalog itself does not define the physical backplane assembly.

The [DGX hardware guide](https://docs.nvidia.com/dgx/dgxgb200-user-guide/hardware.html)
documents 1U compute trays containing two Grace CPUs and four GPUs, and 1U switch
trays containing two 72-port NVSwitch ASICs. Despite its URL, the guide covers
both DGX GB200 and DGX GB300: its [index](https://docs.nvidia.com/dgx/dgxgb200-user-guide/index.html)
states the GB200 and GB300 scope, and the Hardware page gives parallel DGX GB300
figures and rows. Each GB300 tray and NVSwitch fact records that scope evidence, an
exact section and statement, and any GB300 enterprise reference corroboration under
`fact_sources` (RT-ARCH-150). The
[GB200 architecture description](https://developer.nvidia.com/blog/nvidia-gb200-nvl72-delivers-trillion-parameter-llm-training-and-real-time-inference/)
and [GB300 reference architecture](https://docs.nvidia.com/enterprise-reference-architectures/nvl72-ai-factory/latest/components.html#nvidia-nvlink-switch-tray)
establish 18 fifth-generation NVLink interfaces per GPU. The wrapper maps preserve
each chip owner; two ASICs do not become two physical trays.

Each interface bit denotes a complete logical NVLink attachment. `nvlinkN`,
`gpus[N]` and `asics[N]` are local model identities, not vendor connector labels,
mechanical pin numbers or asserted silkscreen locations. The catalog leaves
connector geometry, electrical lane maps, operating rate, cartridge membership,
length, package memory capacity and unmodeled internals unknown. Aggregate
bidirectional bandwidth does not supply a configured per-direction link rate.
No 0.3 m length or independently replaceable cable count is inferred.

The immutable source metadata and supporting sections are in
`nvl72.sources.json`. Its hashes identify the retrieved HTML bytes; they are
retrieval receipts, not authority seals. The documented hardware manufacturing
revision is unknown. Catalog revision `1` describes this model, while
`source.revision` identifies the publication date or documented page update.
The evidence distinguishes source facts from local naming/export conventions.

The Grace CPU package records also carry 72 physical cores, supported by the
[Grace tuning guide Introduction](https://docs.nvidia.com/dccpu/grace-perf-tuning-guide/index.html)
(updated 2026-10-14). A package count does not create individual core instances,
NUMA membership, runtime CPU IDs or memory capacity. Fact-specific provenance
retains the DGX tray identity source alongside the CPU guide.

Beyond the CPU package count, only the shared NVLink inventory is modeled here. The DGX guide describes GB200
ConnectX-7 400G and GB300 ConnectX-8 800G cluster interfaces, and two BlueField-3
DPUs per tray. The GB300 enterprise reference profile describes one BlueField-3
DPU and a different adapter port configuration. Those configurations are not
merged into one device specification. Existing GB200/Aria 800G examples remain
configured models; this catalog does not relabel their assumptions as DGX facts.

Native engine integration preserves typed NVLink GPU/ASIC attachment and
rack-scoped logical links. GPU ports remain distinct from Ethernet NICs; explicit
ASIC forwarding stays within its chip owner. Logical graph relations have no
physical cable identity or length. The separate illustrative topology defines
local endpoint ordinals and GPU/ASIC incidence without claiming vendor cartridge
wiring. Full backplane assembly/BOM/failure behavior remains tracked by RT-ARCH-119.

Verification: `RACKTWIN_YOSYS=/path/to/yosys cargo test -p fabric-verilog --test integration nvidia_specifications::`.
This checks schema binding, exact widths, unknown facts, provenance, real HDL
elaboration, each exported bit and generated chip population. It does not certify
native graph connectivity or source-to-system-model refinement.
