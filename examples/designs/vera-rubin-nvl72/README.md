# Vera Rubin NVL72 scale-up and scale-out

One scalable unit (SU) of the reference architecture contains three
liquid-cooled compute racks, 54 trays and 216 Rubin GPUs. Two additional
configured racks house the east-west Ethernet fabric. Follow a GPU through
its local NVLink 6 attachments or compare its two independent Ethernet paths.

```sh
g=/tmp/rubin.graph
computwin build examples/designs/vera-rubin-nvl72/design.v -o "$g"
computwin validate "$g" --sources examples/designs/vera-rubin-nvl72/design.v --format json
computwin target brief "$g" --json
computwin reach "$g" 'unit/compute[0]/rack/hosts[0]/node/nv0' \
    'unit/compute[0]/rack/hosts[17]/node/nv108'
computwin reach "$g" 'unit/compute[0]/rack/hosts[0]/node/nic0' \
    'unit/compute[2]/rack/hosts[17]/node/nic6'
PYTHONPATH=python/computwin_topology/src python3 examples/showcase/node_resources.py \
    "$g" 'unit/compute[0]/rack/hosts[0]/node'
```

The [inference walkthrough](../../llm-topology/README.md#plan-inference-on-a-vera-rubin-nvl72-rack)
uses the Node client to capture the first rack. The Python workload client
then compares four ways of assigning the 72 GPU packages to decoder replicas.

## Scale-up inside one rack

- Each of the 18 trays has two host processor motherboards. Each board
  pairs one 88-core Vera CPU with two dual-die Rubin GPUs through
  NVLink-C2C. The model counts four packages and eight GPU dies per
  tray. NVLink-C2C wiring and CPU-to-NIC affinity are outside its graph.
- The rack has 36 CPUs, 3,168 physical CPU cores, 54 TB aggregate
  LPDDR5x and 72 × 288 GB HBM4. Host memory is stored once at rack
  scope. HBM is on the GPU packages. Both values use decimal units.
- Each tray contains four modules with two ConnectX-9 SuperNICs and
  one E1.S NVMe drive each, one E1.S boot drive and a BlueField-4
  DPU. Disk capacities remain unknown.
- Nine switch trays each contain four NVSwitch ASICs. One link from
  every GPU to every ASIC gives `72 × 36 = 2,592` GPU-to-switch links
  per rack and 7,776 per SU. Each switch tray exports 288 terminals.
  The [rack](rack.v) connects GPU `g` on a compute tray to ASIC `a`
  through terminal `nv(36*g+a)`. The first query crosses ASIC 0 between
  GPU 0 of tray 0 and GPU 3 of tray 17.

The [constraints](constraints.tcl) declare 36 networks in each compute
rack. Network `asic0` contains `nv0`, `nv36`, `nv72` and `nv108` from each of
18 trays. Each network has 72 GPU terminals. A path through a switch
uses two logical links and two forwarding edges, giving the four-edge
limit in the source and the first saved query. ASIC 35 uses ports
`nv35`, `nv71`, `nv107` and `nv143` and sits in switch tray 8 at position 3.

An individual GPU does not forward between its independent terminals.
This gives 108 switch stars and two Ethernet planes in the full SU.
For rank placement, group the 36 port identities by the GPU that owns
them. A GPU participates in all 36 stars of its rack. The hop count
alone gives no latency, internal cable length or available bandwidth.

The bridge report counts 8,208 single-homed endpoint attachments. That
includes 432 Ethernet drops and 7,776 named logical links. Use the cable
inventory for physical quantities. The logical links add no cable assemblies.

## Scale-out across the three racks

In each plane, four rail-aligned leaves serve the same four GPU positions
across all trays. GPU `g` uses `nic(2*g+p)` on plane `p`. The two connections
use separate cages. Two 800 GbE circuits share each populated 1.6 Tb/s
OSFP. One modeled lane per switch face represents the entire circuit.
Electrical lanes, connectors and exact panel numbering are unspecified by
that logical mapping.

| Resource | One plane | Both planes |
| --- | ---: | ---: |
| Compute-facing 800 GbE links | 216 | 432 |
| Leaf / spine switches | 4 / 2 | 8 / 4 |
| Leaf–spine links | 216 | 432 |
| Dual-port optics, compute / leaf down / inter-switch ends | 108 / 108 / 216 | 216 / 216 / 432 |

Each 128-port switch uses 108 circuits in 54 cages. Each leaf has
54 downlinks and 27 links to each spine. Each spine accepts 27 links
from each of four leaves. The saved model has 39 switch devices
(27 NVLink trays and 12 Ethernet switches), 864 optical cables and
864 transceivers. The two 216-member Ethernet domains each have a
ten-edge bound. The `scale_out` contract verifies disjoint switches
and cables. Changing the second query's destination to `nic7` crosses
planes. A missing witness alone cannot prove isolation.

The vendor lists SN6600-LD, SN6600-AC and SN6810-LD alternatives.
The logical port model leaves the SKU open. Placement, the LC duplex
stand-in, optical pairing order, 15 m drops and 5 m switch cables are
design choices. Cable reach is unassessed. Set `RACKS` to 1 or 2 for
smaller experiments with the same switch counts and fewer populated
ports. Only the three-rack build represents this SU.

## Boundary and sources

NVIDIA specifies up to 227 kW thermal design power per compute rack,
four 110 kW power shelves with six 18.3 kW supplies each, liquid cooling
and two SN2201 management switches. Thermal design power and redundant
supply capacity cannot establish electrical draw. Management, power,
storage networking, coolant distribution and service racks are omitted.
The separate [GB300 two-SU project](../nvidia-gb300-ai-factory-2su/README.md)
preserves the earlier generation's wiring.

NVIDIA Vera Rubin NVL72 AI Factory online reference, retrieved 2026-12-13,
with no version printed on the selected pages.

- [System Hardware, figures 1–4 and table 2](https://docs.nvidia.com/reference-architectures/vera-rubin-nvl72-ai-factory/system-hardware) for the tray, equipment and GPU-to-ASIC links.
- [Network Logical Architecture, table 5 and figure 16](https://docs.nvidia.com/reference-architectures/vera-rubin-nvl72-ai-factory/network-logical-architecture) for port counts, optical counts, planes and rails.
- [Data Center Design](https://docs.nvidia.com/reference-architectures/vera-rubin-nvl72-ai-factory/data-center-design) for the broader facility context.
