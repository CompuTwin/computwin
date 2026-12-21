# Native Verilog designs

Use these projects to author a system model with ordinary modules, named ports,
parameters and generate loops. [Build the CLI from this checkout](../../docs/site/cli/docs/learning/setup.md)
and run each project's commands from the repository root. `examples/designs/{name}/design.json` declares
the top, HDL sources, specifications and any Tcl constraints; either that manifest
or its adjacent Verilog top is a CLI entry point.

The project READMEs use that `computwin` binary. To program against a saved
design, [start with your coding agent](../../docs/site/cli/docs/learning/coding-agent.md).

The [public machine guide](../showcase/README.md) has owner-scoped queries,
client examples and a guide to interpreting logical paths. Each project
separates source-backed counts from study assumptions and unknowns.

## Datacenters, accelerators and supercomputers

| Project | What to try |
| --- | --- |
| [2 GW spherical space datacenter](space-datacenter-2gw/README.md) | Inspect 32 radiator faces in 3D, trace dual radial fabrics and test the thermal margin |
| [Supercomputer nodes](hpc-node-comparison/README.md) | Compare eight CPU, accelerator, shared-memory and storage inventories by owner |
| [Cray EX cabinets](cray-ex-cabinets/README.md) | Fit a job into Frontier, Aurora, El Capitan or Alps chassis and separate shared storage nodes |
| [LUMI-G electrical group](lumi-g-group/README.md) | Follow a GPU from its CPU memory domain to a Rosetta switch and compare two published connection patterns |
| [Cloud accelerator instances](cloud-accelerator-nodes/README.md) | Compare AWS P5/P6 and Azure ND H100 v5 shapes and reported units |
| [DGX B200 SuperPOD](nvidia-dgx-b200-superpod/README.md) | Map OSFP positions to 248 GPU attachments and follow InfiniBand rails |
| [Vera Rubin NVL72](vera-rubin-nvl72/README.md) | Trace GPU-to-NVSwitch links and independent Ethernet planes across a three-rack scalable unit |
| [Meta Prometheus BAG](meta-prometheus-bag/README.md) | Rewire the same 16 inter-building links between planar and spread layouts |
| [Ironwood TPU7x](ironwood-tpu7x/README.md) | Compare five slice shapes and distinguish chips from chiplets |
| [Trainium3 UltraServer](trainium3-ultraserver/README.md) | Compare two generations of switched scale-up networks and direct peers |
| [CRAY-1](cray-1-vector/README.md) | Observe how padding a vector load changes bank reuse |
| [CM-2 subcube](cm-2-subcube/README.md) | Decode processor and router addresses and follow a bit-flip route |
| [Cray T3E partition](cray-t3e-torus/README.md) | Compare wraparound and opposite-site paths |
| [Blue Gene/L midplane](blue-gene-l-midplane/README.md) | Resolve compute cards into 512 dual-core ASICs and an 8 × 8 × 8 torus |
| [Fugaku Tofu D](fugaku-tofu/README.md) | Open the three outer coordinates into a six-axis network with ten ports per router |

## Reference designs and configured comparisons

| Project | What it demonstrates |
| --- | --- |
| [Site to die](site-to-die/README.md) | Trace signal, power and recovery paths through racks, board traces and a real RTL core. The reference design has 19 acceptance cases. |
| [XIAO UART cluster](xiao-uart-cluster/README.md) | Inspect the pads on two XIAO ESP32-S3 boards and trace each host UART channel through its own carrier wiring. |
| [NanoDC mixed-media bench](nanodc-mixed-media/README.md) | Check two UART data networks and a USB management network, then open a management lead to see which endpoints lose contact. |
| [Illustrative GPU capacities](rack-to-chip-illustrative-gpu/README.md) | Separate authored 40/80 GiB and ordinal 0/1 configuration; original unknown facts preserved; covered in `corpus-shards.json` |
| [Binary cable shuffle](binary-cable-shuffle/README.md) | Fixed reusable two-ended cable part generated from explicit JSON or designer code, including reversed orientation; covered in `corpus-shards.json` |
| [Designer shuffle parts](designer-shuffle/README.md) | Code or explicit maps generate fixed reusable panels and harnesses; exact native mapping and CLI validate/build/source-free reopen pass; covered in `corpus-shards.json` |
| [Minimal leaf/spine](minimal-leaf-spine/README.md) | Start here: eight computers, two leaves, one spine and 16 explicit cables |
| [Rack to chip](rack-to-chip/README.md) | Reusable CPU/GPU computers composed through sockets, chips, memory and network devices |
| [Ranked rack devices](rack-to-chip-ranked/README.md) | Hard device choices and an ordered preference selecting a feasible switch specification |
| [Configured NUMA](numa/README.md) | Explicit machine scope, eight configured domains, unknown dimensions and no invented wiring |
| [Interleaved NUMA](numa-interleaved/README.md) | Reuse the same machine modules with alternate authored domain membership |
| [Fill-in CPU node](fill-in-cpu-node/README.md) | Reusable logical CPU/memory/NIC inventory with exact configured NUMA and unknown hardware dimensions |
| [Fill-in GPU placeholders](fill-in-gpu-node/README.md) | Two generic compute boundaries without inferred GPU chips, capacity or NVLink |
| [Onboarding leaf/spine](onboarding-leaf-spine/README.md) | Original 01 configured 100G fabric and installed optics; exact source and source-free CLI checks pass |
| [Onboarding four planes](onboarding-four-planes/README.md) | Original 02 configured isolated 400G planes and installed optics; exact source and source-free CLI checks pass |
| [Onboarding structured cabling](onboarding-structured-cabling/README.md) | Original 03 exact patches, trunks and passive panel ownership; source-free CLI checks pass |
| [Getting-started 06: checked resolved design](onboarding-checked-resolved/README.md) | Original 06 two computer/leaf legs with 2 m patches and 4 m uplinks; diagnostic-only native counterpart, full source and source-free CLI checks pass |
| [Cut-sheet walkthrough co-constraints](cutsheet-co-constraints/README.md) | Four 100G SFP computers, two leaves and two spines with the rotated 18 m uplink pattern; full source and source-free CLI checks pass |
| [Cut-sheet sample inference](cutsheet-sample-infer/README.md) | Eight 400G MPO12 computers through 8-position rack panels to a leaf with 6 m uplinks; full source and source-free CLI checks pass |
| [C-layout machine](c-layout-machine/README.md) | Explicit shared service resources and tray hierarchy; source/simulation/CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [RISC-V datacenter](riscv-datacenter/README.md) | 16 source-bound 128-core mesh128 RISC-V chips (2,048 cores) in two racks, with authored demo board, tray and rack geometry; the target of the Life workload |
| [RISC-V multi-row hall](riscv-hall/README.md) | Learning-path step 5: four compute rows of eight compute racks and two leaf racks plus two hall-end spine racks, 42 racks and 256 of the same chips; a 19-rack, 16-chip developer tuple |
| [HDD stream](hdd-stream/README.md) | Configured storage stages and shared host/fabric resources; source/simulation/CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Facility evolution: ideal](facility-evolution-01_ideal/README.md) | Full configured 32-computer fabric with exact room/pathway declarations and unassigned routes; full source/CLI focused tested; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Diagnostic ideal weighted hall](facility-evolution-ideal-weighted/README.md) | Diagnostic `02-ideal-weighted` case: 32 computers, four leaves, one spine, twelve patch panels and thirteen racks with 6 m trunks and 1 m patches; two straight corridors keep their mass and fill limits; no column, bypass or assigned route |
| [Facility evolution: column](facility-evolution-02_column_introduced/README.md) | Same reusable fabric with authored column/keepout; source geometry inconsistencies remain visible, full source/CLI focused tested; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Facility evolution: bypass](facility-evolution-03_column_bypass/README.md) | Full original straight/west/east corridor declarations, blocked straight segment and unassigned routes; full source/CLI focused tested; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Facility evolution: weighted trunks](facility-evolution-04_weighted_trunks/README.md) | Step03 plus typed cable class mass and a measured rack-pair trunk override; full source mechanics/CLI focused tested; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Facility evolution: segment-limited split](facility-evolution-05_segment_limited_split/README.md) | Step04 plus authored segment bundle limits and auto split; full source mechanics/CLI focused tested; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Facility constraints](facility-constraints/README.md) | Corrective control of the facility-constraints original: full 32-computer fabric, optics, geometry with both obstacles, pathways and policies; no power budget, because the original's 80 kW PDU cap has unknown member power (the cap is the rejected negative fixture); focused tested |
| [A100 brownfield fixed racks](a100-brownfield-fixed-racks/README.md) | Full original 40-computer installation with logical NVLink; explicit part facts preserved; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [A100 GPU budget](a100-brownfield-gpu-target/README.md) | Reusable configured compute-rack sizing; source/CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [A100 power budget](a100-brownfield-power-bound/README.md) | Explicit compute-rack power budget and source-specific wiring; source/CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [NVL72 greenfield fill](nvl72-greenfield-fill/README.md) | Distinct full 144-tray source with cooling/power inventory and four dual-MPO8 rails; full source oracle and source-free CLI focused tested; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Single-trunk lane diversity](lane-diversity-single-trunk/README.md) | Full 64-computer configured MPO32 source with reusable rack generation; full source, generated populations and source-free CLI focused green; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Switch-side MPO8 breakout](lane-diversity-breakout-2xmpo8/README.md) | Full 64-computer, two-plane source with separate NIC optics and dual-face switch optics; full source, 1–4-rack populations and source-free CLI focused green; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Lane per connector](lane-diversity-lane-per-connector/README.md) | Full 64-computer, sixteen-plane source with sixteen one-face LC NICs per computer via the reusable one-face lane library; full source and source-free CLI focused green; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Cross-row lane diversity](lane-diversity-cross-row-diversity/README.md) | Full 128-computer, two-row, eight-plane source with two spines per plane, same one-face lane library; full source and source-free CLI focused green; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [800G optic, eight LC faces](lane-diversity-800g-8xlc/README.md) | One 800G optic whose eight lanes reach eight planes; LC faces direct to an LC panel; full source, lane-face mutations and source-free CLI focused green; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [800G optic, two MPO8 faces](lane-diversity-800g-2xmpo8/README.md) | One 800G optic whose eight lanes reach eight planes; MPO faces through a breakout cassette; full source, lane-face mutations and source-free CLI focused green; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [800G optic, one MPO16 face](lane-diversity-800g-1xmpo16/README.md) | One 800G optic whose eight lanes reach eight planes; MPO faces through a breakout cassette; full source, lane-face mutations and source-free CLI focused green; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Oriented frames: a buckyball of 32 pods](oriented-frames/README.md) | 32 pods placed on the 32 faces of a truncated icosahedron, each by one frame of a position and orientation axes (`RT_ORIENTATION_AXES`, directions as `a + b*phi`), one pod block however it is turned; positions and orientations checked against the closed forms (RT-ARCH-820 stage a) |
| [Lane-level two-stage shuffle](lane-shuffle-two-stage/README.md) | One plane at lane level: 400G uplinks as 4 x 100G lanes, a 16-lane end-of-row shuffle part, trunks, breakout cassettes and chassis spines with single-lane ports; wiring, hop bound, bandwidth and failure sets checked by analysis |
| [Lane-level two-stage shuffle at 800G](lane-shuffle-800g/README.md) | One octet at 800G: eight leaves with whole 800G downlinks beside two 8 x 100G MPO-16 uplink faces, a 64-lane 8 x 8 shuffle part in a tray, trunks landing whole on spine ports through a patch frame; wiring, optical, polarity, latency and failure sets checked by analysis |
| [Striped row, 800G, 32-plane-style single-plane leaves](striped-row-800g/README.md) | A row pair at lane level: nodes with 800G NICs split into 400G breakouts, vertical trunks of one connector per node, 2U nine-module patch panel trays of 4 x 4 lane shuffle modules breaking out to single-plane leaves, a two-face shuffle part merging the two rows at the row end, patch frames and spines in four spine halls; wiring, failure units, optical, polarity and latency facts checked by analysis |
| [800G optic, two MPO8 faces, two leaf rows](lane-diversity-800g-2xmpo8-two-leaf-rows/README.md) | One 800G optic whose eight lanes reach eight planes; MPO faces through a breakout cassette, planes split over two leaf rows; full source, lane-face mutations and source-free CLI focused green; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Azure-inspired AI cluster](azure-ai-inspired/README.md) | Generated 576-computer configured source, logical NVLink and four Ethernet planes; full original oracle engine 2/2 and source-free CLI 1/1 pass |
| [Meta F16-inspired fabric](meta-f16-inspired/README.md) | Full 64-computer, 512-switch configured intent sketch; structure has a separate counterpart preserving unknown plane facts; covered in `corpus-shards.json` (`mid` shard, cluster gate via `make test-k8s`) |
| [Meta F16 structure counterpart](meta-f16-structure/README.md) | Independent structure facts and unknown plane ordinals; covered in `corpus-shards.json` (`mid` shard, cluster gate via `make test-k8s`) |
| [Meta DSF-inspired fabric](meta-dsf-inspired/README.md) | Full 256-computer, eight-rail intent; source/CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Procurement fabric](procurement-fabric/README.md) | Two configured 100G planes with exact installed optics and unpriced procurement artifacts; engine/CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Failure-analysis fabric](failure-demo/README.md) | Single-homed 400G computers and alternate spine paths; physical cable failure CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Custom pairing](custom-pairing/README.md) | Explicit per-NIC correction of the original callback/isolation conflict, panel ordering and configured 100G optics; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [MPO8 direct](mpo8-direct/README.md) | Configured 25G MPO8 panel paths and reusable rack modules; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Dual-row leaves](dual-row-leaf/README.md) | Two rows of configured 25G devices with exact panel ordering; source and source-free CLI checks pass |
| [Permuted breakout](permuted-breakout/README.md) | Fixed source-to-leaf permutation with explicit panel faces; source and source-free CLI checks pass |
| [Dedicated spine hall](dedicated-spine-hall/README.md) | Separate compute and spine halls with explicit uplinks and placement; source and source-free CLI checks pass |
| [Jupiter-inspired source](jupiter-source/README.md) | Configured 256-computer three-tier fabric; complete source, placement and source-free CLI checks pass |
| [Source fat-tree k4](fat-tree-k4/README.md) | 16 computers and original rotating shared-spine wiring; exact source/source-free CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Dragonfly intent](dragonfly-source/README.md) | Four logical DragonflyGroup scopes, configured 32-port routers and explicit endpoint roles; RT186 exact ownership/source-free checks and review pass |
| [Dragonfly structure](dragonfly-source-structure/README.md) | Separate pinned original with four physical Rows; shares wiring/hardware and preserves exact rack ownership; RT186 exact source/source-free checks and review pass |
| [ib-cluster-64](ib-cluster-64/README.md) | Configured InfiniBand rails and passive panels; exact source and source-free CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [ib-nonblocking-64](ib-nonblocking-64/README.md) | Configured InfiniBand rails and passive panels; exact source and source-free CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [ib-fat-tree-128](ib-fat-tree-128/README.md) | Configured InfiniBand rails and passive panels; exact source and source-free CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [ib-cluster-256](ib-cluster-256/README.md) | Configured InfiniBand rails and passive panels; exact source and source-free CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Onboarding rack elevation](onboarding-rack-elevation/README.md) | Original 04 exact rack placements, Ethernet physical paths and GPU/NVSwitch logical ownership; engine and source-free CLI checks pass |
| [Original three-tier CLOS](clos-source/README.md) | Original128-computer GPU/tray fabric with exact Ethernet, logical NVLink ownership and source-derived placement; focused engine/CLI pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Mixed-height AI](mixed-height-ai/README.md) | Original four-rack 1U/4U, 400G and passive panels; engine/CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Mixed-height enterprise](mixed-height-enterprise/README.md) | Original four-rack 1U/4U, 100G and passive panels; engine/CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Onboarding AI training](onboarding-ai-training/README.md) | Original 05 editable GPU budget, partial rows and three-tier physical paths; engine and source-free CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Onboarding AI cluster128](onboarding-ai-cluster-128/README.md) | Original generic eight-GPU computers, 32-port Ethernet and exact panel paths; engine and source-free CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Edge modular 90kW intent](edge-modular-90kw/README.md) | 48 configured 25G computers, passive panels and source rack packing; focused engine/CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`), no inferred power budget |
| [Enterprise 240kW intent](enterprise-240kw/README.md) | 80 configured 25G computers using the same reusable modules; focused engine/CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`), no inferred power budget |
| [Edge structural source](edge-modular-structure/README.md) | Separate 24-position leaf panels and unknown rate/optic facts; focused engine/source-free CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Enterprise structural source](enterprise-structure/README.md) | Separate 64-position 2U leaf panels and 32 uplinks per leaf; focused engine/source-free CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Clos](clos/README.md) | Parameterized three-tier fabric, 16 switches and 24 cables at the default size |
| [Mesh](mesh/README.md) | Two-dimensional generate loops and explicit boundary ports |
| [Torus](torus/README.md) | Wraparound links and distinct physical ports for parallel neighbor links |
| [Hypercube](hypercube/README.md) | Exact XOR neighbors, one cable per undirected pair |
| [Dragonfly](dragonfly/README.md) | Group-local and inter-group links with per-router port budgets |
| [CM-2-style hypercube](cm2-hypercube/README.md) | A larger configured sketch: 4,096 routers and 28,672 cables at twelve dimensions |
| [CM-2 showcase original](showcase-cm-2/README.md) | Full 12D CM-2-style hypercube original: 4,096 racks with rows, positions and rack units, 61,440 SFP/LC 1G optics and 28,672 cables, compared with the expanded original; grid-row nesting and endpoint overflow are asserted boundaries. |
| [Power-capped datacenter](datacenter/README.md) | 181 configured compute racks, two isolated planes, passive panels and explicit power/hop/placement constraints |
| [Configured NVL72 rack and Ethernet fabric](nvl72-one-rack/README.md) | One configured GB200 compute rack, four Ethernet planes, passive panels and independently checked endpoint/ownership maps |
| [Two configured NVL72 racks and Ethernet fabric](nvl72-two-racks/README.md) | Two configured GB200 compute racks sharing the four-plane Ethernet fabric, with source-free saved-model checks |
| [OCP OPG256 backend](opg256-backend/README.md) | Exact 512 compute-to-leaf and 256 leaf-to-spine backend links with mixed 400G/800G faces |
| [OCP OPG256 shared NIC inventory](opg256-shared-nics/README.md) | The same backend plus 64 uncabled frontend faces; intentionally fails ordinary compute-port coverage |
| [OCP OPG256 dual-plane, full](opg256-full/README.md) | All 896 backend and frontend pairs: 32 computers, 15 switches, three reachability domains; full source and source-free CLI checks pass |
| [NVIDIA SN5600 product fixture](hardware-nvidia-sn5600/README.md) | Exact 920-9N42F-00RI-7C0, configured optical faces and reusable two-tier wiring |
| [NVIDIA QM9700 product fixture](hardware-nvidia-qm9700/README.md) | Exact 920-9B210-00FN-0M0, configured optical faces and reusable two-tier wiring |
| [Arista 7060X6-64PE product fixture](hardware-arista-7060x6-64pe/README.md) | Exact DCS-7060X6-64PE-F, configured optical faces and reusable two-tier wiring |
| [Cisco N9364E-SG2-O product fixture](hardware-cisco-n9364e-sg2-o/README.md) | Exact N9364E-SG2-O, configured optical faces and reusable two-tier wiring |
| [GB200 NVL72 logical rack](nvl72-gb200/README.md) | Source-backed chip/tray inventory with separately authored logical NVLink incidence |
| [Two GB300 NVL72 logical racks](nvl72-gb300-two-racks/README.md) | Reuse the same rack module twice with distinct chip ownership and no inferred inter-rack links |
| [GB300 AI factory, 2 SU](nvidia-gb300-ai-factory-2su/README.md) | Source-free translation of the 2-SU dual-plane original; the engine oracle compares the complete pinned original with mutation controls, and source-free CLI build/reopen/validate passes; source-free artifact export passes |
| [GB300 AI factory, 4 SU](nvidia-gb300-ai-factory-4su/README.md) | The same shared library at 4 SU, compared with its own original; source-free artifact export passes |
| [GB300 AI factory, 8 SU](nvidia-gb300-ai-factory-8su/README.md) | The same shared library at 8 SU, compared with its own original, with 4-SU parameters rejected; the super-spine conflict stays Unknown; source-free artifact export passes |
| [DGX H100 SuperPOD](nvidia-dgx-h100-superpod/README.md) | Intent counterpart (32 DGX, 8 NVLink domains) with explicit plane ordinals; structure has a separate counterpart preserving unknown plane facts |
| [DGX H100 SuperPOD structure counterpart](nvidia-dgx-h100-superpod-structure/README.md) | Independent structure facts and unknown plane ordinals; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [GB200 AI pod 960kW](gb200-ai-pod-960kw/README.md) | Full 252-tray, four-plane NVL72 CLOS from the intent original; structure has its own counterpart; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [GB200 AI pod 960kW structure](gb200-ai-pod-960kw-structure/README.md) | Independently pinned structure with unknown plane ordinals; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [GB200 NVL72 32-plane dual row](gb200-dual-row/README.md) | Full dual-row NVL72 CLOS with core tier from the intent original; structure has its own counterpart; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [GB200 NVL72 dual row structure](gb200-dual-row-structure/README.md) | Independently pinned structure with unknown plane ordinals; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [GB200 NVL72 four-plane breakout](gb200-4plane-breakout/README.md) | Full four-plane NVL72 CLOS original; full source oracle and source-free CLI focused green; source-free artifact export passes |
| [Named 200MW AI hyperscale](hyperscale-200mw/README.md) | Full 1,408-tray, two-plane original (811,008 logical NVLink incidences, 368 racks, 272 panels); covered in `corpus-shards.json` (`200mw` shard, cluster gate via `make test-k8s`) |
| [Named 200MW hyperscale structure](hyperscale-200mw-structure/README.md) | Separately compared hand-authored structure original; unslotted compute panel elevation kept unknown; covered in `corpus-shards.json` (`200mw-structure` shard, cluster gate via `make test-k8s`) |
| [Named 200MW hyperscale, four planes](hyperscale-200mw-planar/README.md) | Full four-plane intent original; structure has a separate counterpart preserving unknown plane ordinals; covered in `corpus-shards.json` (`200mw-planar` shard, cluster gate via `make test-k8s`) |
| [Named 200MW four-plane structure counterpart](hyperscale-200mw-planar-structure/README.md) | Independent structure facts and unknown plane ordinals; covered in `corpus-shards.json` (`200mw-planar-structure` shard, cluster gate via `make test-k8s`) |
| [GB200 NVL72 16-rack](gb200-16rack/README.md) | Full 16-rack, eight-spine NVL72 CLOS original; full source oracle and source-free CLI focused green; source-free artifact export passes |
| [GB200 NVL72 16-plane merged core](gb200-merged-core/README.md) | Full single-row merged-core NVL72 CLOS from the intent original; structure has its own counterpart; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [GB200 NVL72 merged core structure](gb200-merged-core-structure/README.md) | Independently pinned structure with unknown plane ordinals; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [GB200 NVL72 Aria 800G](gb200-aria-800g/README.md) | Full Aria direct-attach leaf and 288-position trunk-panel fabric from the intent original; structure has its own counterpart; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [GB200 NVL72 Aria 800G structure](gb200-aria-800g-structure/README.md) | Independently pinned structure with unknown plane ordinals; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [GB200 AI pod liquid structure](gb200-ai-pod-liquid/README.md) | Full 16-node liquid pod with panel-frame racks, opaque parts and panel modules; full source oracle and source-free CLI focused green; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [GB200 single-hall leaf, 32 lane planes](gb200-single-hall-leaf/README.md) | Ten NVL72 racks with 32 lane-unit planes through 1:4 MPO8-to-LC breakout panels; full source oracle. |
| [GB200 NVL72 Aria 800G pod](gb200-nvl72-aria-800g-pod/README.md) | The `gb200-nvl72-pod` program (eight compute racks, two tier-0 racks, four planes, 1,152 MPO-8 faces, 3,456 cable segments) with the Aria switch part and `MPO-CHASSIS` panels, via `VARIANT=1`; parity in `verilog_gb200_nvl72_aria_800g_pod_source.rs` |
| [GB200 NVL72 pod](gb200-nvl72-pod/README.md) | Eight NVL72 compute racks and two tier-0 switch racks across four CLOS planes, with two MPO-8 faces per NIC and 72 GPUs / 18 NVSwitches per compute rack |
| [aws-efa-inspired](aws-efa-inspired/README.md) | Configured AWS-inspired sketch with shared leaf racks and exact logical NVLink ownership; focused engine/CLI pass including source-derived placement; covered in `corpus-shards.json` (cluster gate via `make test-k8s`), no vendor deployment claim |
| [Minimal structured cabling](minimal-structured-cabling/README.md) | Original configured 25G fabric and exact panel artifacts; engine/CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Top-tier ratio boundary](top-tier-oversub/README.md) | Original ignored ratio preserved as an explicit semantic delta; full source and source-free CLI checks pass; covered in `corpus-shards.json` (cluster gate via `make test-k8s`) |
| [Cray T3E torus](showcase-cray-t3e/README.md) | Full original 2,048-blade 3-D torus with installed optics; full source and source-free CLI checks pass |
| [Jaguar torus](showcase-jaguar/README.md) | Full original 18,688 computers and 18,720 routers in 390 racks, including router-only blades; full source and source-free CLI checks pass |
| [Blue Gene/L torus](showcase-blue-gene-l/README.md) | Full original 65,536-blade torus in 2,048 racks with authored resource budgets; full source and source-free CLI checks pass |
| [Fugaku outer grid](showcase-fugaku/README.md) | 13,248 configured sites for the first three Tofu D dimensions, with 12 nodes per outer coordinate in the published machine |
| [CM-5 fat tree](showcase-cm-5/README.md) | Full original 16 rows, 1,024 single-NIC computers, 32 leaves and a 16-spine row (CLOS library); full source and source-free CLI checks pass |
| [LUMI-G Dragonfly](showcase-lumi/README.md) | 2,978 nodes with four NICs in 24 groups. Compare balanced placement with [23 groups of 124 and one of 126](showcase-lumi/design-population.json) |
| [Alps Dragonfly](showcase-alps/README.md) | Full original 24 groups of 32 routers, 2,688 computers with 4 NICs; full source and source-free CLI checks pass |
| [Summit planes](showcase-summit/README.md) | Full original 24×24 compute racks, 4,608 computers with 2 NICs, two isolated leaf/spine/core planes; no link protocol asserted; full source and source-free CLI checks pass |
| [Frontier Dragonfly](showcase-frontier/README.md) | Compare 9,408 nodes across 74 groups with [9,856 across 77](showcase-frontier/design-population.json), four NICs per node |
| [El Capitan Dragonfly](showcase-el-capitan/README.md) | Compare 11,136 nodes across 88 groups with [11,520 across 90](showcase-el-capitan/design-population.json), four NICs per node |
| [Aurora Dragonfly](showcase-aurora/README.md) | Compare 10,624 nodes across 128 groups with [166 groups of 64](showcase-aurora/design-population.json), eight NICs per node |
| [Colossus planes](showcase-colossus/README.md) | Full original 17 halls, 3,125 compute racks, 25,000 computers with 8 NICs, eight isolated multi-hall leaf/spine/core planes; no link protocol asserted; with measured resource budgets; full source and large source-free CLI checks pass in release |

Dependencies are explicit manifest inputs. Shared [modules](../../libraries/README.md)
express composition; [specifications](../../specifications/README.md) supply
hardware facts. The NVL72 projects distinguish vendor inventory from illustrative
terminal assignments, while most fabric examples use configured illustrative
devices. A familiar product or topology name does not supply missing facts.

Build writes a graph directory containing the persisted system model and its
integrity sidecar. `inspect` can read that output without elaborating HDL again.
Logical links and ASIC forwarding are separate from physical cable identities;
they do not supply a cable BOM. Current native authority is `diagnostic_only`.

These are implemented projects, not a declaration of complete corpus parity or
final migration qualification. The full CM-2 default is a substantial scale run;
use a smaller declared dimension while experimenting. Datacenter full-scale qualification
and unknown NVL72 mechanical assemblies remain tracked in the
prioritized list. The
[parent catalog](../README.md) describes the other example folders.

`make -C examples` runs every project against the explicit
[validation outcomes](validation-outcomes.json). The shared OPG256 example must
fail with exactly `E2:NicCoverage` for 64 uncabled frontend faces. It is neither
skipped nor counted as a positively validated network. All other projects are
expected to validate successfully; warnings remain visible.
