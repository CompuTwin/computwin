# Component specifications

The [NVIDIA NVL72 catalog](nvidia/README.md) contains source-backed GB200 and
GB300 chip/tray inventory modules. The native
[GB200](../examples/designs/nvl72-gb200/README.md) and
[GB300](../examples/designs/nvl72-gb300-two-racks/README.md) examples combine them
with separately authored illustrative logical links. Vendor mechanical pinouts
and assembly details remain unknown; logical connectivity does not establish them.

`illustrative.json` contains authored physical models for the runnable Verilog
examples. These are configured fixtures, not claims about a vendor product.
Each `rt_spec` attribute selects one immutable specification identity. Physical
terminal IDs, exact interface maps, supported modes, dimensions and quantities
come from this file rather than module names or HDL vector widths.

Configured specifications under `configured/` cite the authored files they
were migrated from in `source.reference`, with each file's sha256 in
`source.revision`. Most of those files are no longer in the tree. To check one,
find the commit that deleted it and hash the file as it was just before:

```sh
c=$(git log --all --diff-filter=D --format=%H -1 -- examples/inspired/azure_ai_cluster.intent.yaml)
git show "$c^:examples/inspired/azure_ai_cluster.intent.yaml" | shasum -a 256
```

These are authored illustrative facts, not vendor facts. Vendor-sourced facts
carry the document URL, revision and retrieval date in
[`configured/hardware-reference.sources.json`](configured/hardware-reference.sources.json).

A cable, passive part, optical mode or connector entry may state optical loss facts (RT-ARCH-817:
`attenuation`, `mated_pairs`, `internal_loss`, `max_channel_insertion_loss`, `reach`,
`mated_pair_loss`, and the fiber and polarity facts `fiber`, `polarity`, `face_adapter`, `fiber_map`, `fiber_type`, reach `by_grade`; see [Optical loss budget](../docs/contracts/verilog-design-conventions.md#optical-loss-budget)).
A cable, passive part or mode may state latency facts in whole picoseconds (RT-ARCH-818:
`propagation_delay`, `internal_latency`, `forwarding_latency`, `optic_latency`; see
[Latency bound](../docs/contracts/verilog-design-conventions.md#latency-bound)), under the same
source rule.
Each is a sourced fact (URL and retrieval date) or marked configured intent in its source title;
`configured/lane-shuffle-two-stage.json`, `configured/lane-shuffle-800g.json`,
`configured/striped-row-800g.json` and `configured/lane-diversity-800g-2xmpo8.json` state
configured-intent figures that nothing sources.

A device or panel specification may carry `faceplate_numbering` (RT-ARCH-813),
the vendor's label for each terminal, with its own source (see
[Vendor faceplate numbering](../docs/contracts/verilog-design-conventions.md)).
In `configured/hardware-reference.json` the NVIDIA SN5600 (`swp<N>s<lane>`) and
QM9700 (`1/<cage>/<port>`) switches have it, from their hardware manuals; the
Arista and Cisco switches do not, because their data sheets state no port
naming.

A specification file may also carry a `connectors` array that adds connector types to the built-in
catalog for the design that lists the file: a pin header, a power inlet, a USB plug and receptacle.
Each entry names its `kind`, its `positions`, optionally its `active_pairs`, the entries it
`mates_with` and what each contact carries. See
[Design connector catalog](../docs/contracts/verilog-design-conventions.md#design-connector-catalog).
[`examples/designs/site-to-die/connectors.json`](../examples/designs/site-to-die/connectors.json)
is an example.

<a id="illustrative-rack-v1"></a>
## Illustrative rack, revision 1

The baseline has eight 2U computers in a 42U rack and two 1U ToR switches. Two
spine switches are outside that rack. Every computer contains two sockets, each
with one CPU package, one eight-core die, four DIMMs, one PCIe switch, one NIC
controller and one NVMe device/controller. Four computers additionally contain
one GPU package per socket. CPU-only computers explicitly declare zero GPUs.

Each DIMM has eight DRAM packages and an explicitly authored 8 GiB capacity.
DRAM package capacities remain unknown; no division supplies them. GPU package
capacity, execution ordinal and internal population remain unknown in the shipped
baseline. A specification may author `facts.cuda_ordinal` (unit `ordinal`) only on
an exact `gpu_package`. It is a configured execution identity, never a count:
computer-level ordinals and two GPUs in one owner sharing an ordinal are rejected. PCIe generation 4 and
x16/x8/x4 attachment widths are authored; service throughput and nonblocking
switch capacity are not inferred from those labels.

The external fixture uses 100 Gb/s Ethernet, duplex fiber, `LcDuplex` connectors,
and explicit 2 m server cables or 8 m fabric uplinks. Each attachment bit models
one complete protocol link. It does not silently represent one electrical lane.
The fixture specifies compatible terminations, not a vendor transceiver BOM or
world-space route geometry. A required fact absent from the selected model must
be supplied by correcting the specification.

Internal links are separate `internal_link` instances. Each DIMM's shared bus
retains one identity and nine terminal attachments, rather than eight independent
external cables. Exact mode generation, lanes and rate survive into native
terminal facts. Export declarations bind wrapper interfaces to physical child
terminals and must agree with actual HDL wiring.

`inventory_complete: true` certifies the owned population at that model's stated
granularity. On the computer it checks the declared GPU package count; on the
CPU die it checks the core count. It does not claim complete knowledge of GPU
microarchitecture or other unpublished internals. Omitted completeness leaves
opaque product counts distinct from an enumerated component population.

NUMA sockets, domains and memberships are explicit relative component references.
Membership is configuration, not measured latency, runtime CPU numbering or a
workload placement decision. Conditional membership uses a typed parameter-equality
condition; it cannot create an absent HDL instance.

<a id="illustrative-power-v1"></a>
## Illustrative power equipment, revision 1

[`configured/illustrative-power.json`](configured/illustrative-power.json) holds a
utility feed, a PDU, a server PSU, a power cord, a dual-input server, a dual-input
leaf switch and a rack that holds them. Power is authored as connections: a source has
power-out terminals, a load power-in terminals and a cord joins one to the other, so the
power budget, voltage and sourcing checks apply (see `computwin validate --help`). Voltage
ranges, current limits and draws are configured example values, not vendor facts. The
[modules](../libraries/devices/power_equipment.v) and the
[rack](../libraries/topologies/powered_rack.v) instantiate them, and
`computwin init DIR --template dual-rack-power` is the worked example.

## Fill-in configurations

[`configured/machine-templates.json`](configured/machine-templates.json) retains
source-hash-attributed logical inventory from the CPU/GPU fill-in templates.
CPU groups are not enumerated packages or cores, memory groups have unknown
capacity, and configured socket labels do not assert physical sockets. The GPU
placeholder specification exposes a generic computer NIC boundary and makes no
claim about GPU population, bandwidth, NVLink membership or physical dimensions.
The reusable [machine modules](../libraries/devices/machine_templates.v) provide
composition; the two [native projects](../examples/designs/README.md) are entry points.

## Configured product profiles and installed optics

Computer, switch, rack, panel and cable specifications can declare an opaque
`part_number`. The engine preserves it with quantity one per physical instance;
its spelling does not establish a manufacturer, model, dimension or capability.
Panel specifications can additionally declare installed module inventory:

```json
{
  "part_number": "PANEL-ID",
  "panel": {
    "modules": [{"part_number": "ADAPTER-ID", "quantity": 3}]
  }
}
```

This fragment supplements the panel's required faces and wiring. Quantities
must be positive integers. Module entries do not add ports or infer adapters;
terminal geometry and continuity must still be authored explicitly. Saved
system models retain these identities and reject inventory that disagrees with
their captured specifications. Facility scopes cannot declare physical parts.

[`configured/hardware-reference.json`](configured/hardware-reference.json) supplies
four exact switch product identities with explicitly configured optical faces.
The [source record](configured/hardware-reference.sources.json) separates primary
platform facts from authored operating geometry and retains the original source
locators, document hashes and unknowns. The
[hardware examples](../examples/designs/README.md) use reusable device modules and
physical wiring with four installed optics per small fabric; vacant cages do not
acquire installed products.

A computer or switch specification may declare `transceivers` referencing its
existing `port_capacity_partitions`. For example:

```json
{
  "transceivers": [
    {
      "id": "xcvr0",
      "partition": "cage0",
      "port_index": 0,
      "port_label": "1",
      "catalog_ref": "authored-catalog-key"
    }
  ]
}
```

The partition supplies the form factor, aggregate capacity and ordered physical
faces. Each face requires an explicit connector type. The optional `part_number`
is an independently authored exact BOM identity; omitting it leaves the product
part unknown. A catalog key never supplies a part number by naming convention.
Identity, cage index and partition membership are unique within a device. Only
explicit bindings become installed transceivers in the system model; a partition
alone describes capacity accounting. Electrical conductor mapping and optical
polish/key/pin-hole facts remain separate from these configured face records.

## Configured onboarding inventory

[`configured/onboarding.json`](configured/onboarding.json) captures the exact
configured SFP/100G/LC and OSFP/400G/MPO8 shapes from original onboarding examples
01/02, with source hashes. These are source configuration claims, not vendor
product qualification. Every explicitly installed optic retains its catalog key;
no part number is inferred. Device depth, chip population and connector position
remain unknown.

[`configured/onboarding-panels.json`](configured/onboarding-panels.json) adds
source-configured 8-position and 16-position passive panels, exact 24-position
row layout and typed rack exports for original onboarding03. Existing configured
400G devices and installed optics are reused unchanged. Panel depth, connector
XYZ and vendor part identity remain unknown; no vendor polarity is inferred.

[`configured/onboarding-elevation.json`](configured/onboarding-elevation.json)
preserves original04's explicit GPU counts, 1U device heights, 64-port Ethernet
switches and exact configured optic inventory. NVLink mode rate, electrical
lanes, physical connectors and NVSwitch ASIC population remain unknown; typed
forwarding and logical point-to-point incidence carry the authored function.

[`configured/onboarding-ai.json`](configured/onboarding-ai.json) preserves the
original05 configured GPU/rack populations, passive panel faces and installed
optics. The rack's 72kW fact has an explicit configured basis and remains in
persisted component bindings; it is not a vendor rating or an authored cap.
Unknown ASIC count, NVLink realization and chip capacities remain unknown.

[`configured/onboarding-cluster.json`](configured/onboarding-cluster.json)
preserves the original AI cluster128 generic eight-GPU computers,32-port switches
and passive panels. The source comment does not establish GB200-NVL72 vendor
identity; no ASIC count, power rating or physical NVLink realization is inferred.

- [Mixed-height configured facts](configured/mixed-height.json): pinned original heights, ports, optic catalog identities and passive faces; no inferred GPU inventory or vendor hardware facts.

- [CLOS intent facts](configured/clos-source.json) and [distinct incomplete structure facts](configured/clos-structure.json) preserve exact source provenance; missing structure switch/cable rates remain unknown.

- [Jupiter-inspired configured facts](configured/jupiter-source.json): pinned generic 100G QSFP-DD/MPO12 inventory, 32/256-face panels and packed racks; no invented chip, vendor product or electrical-lane facts.
