# CM-5 and a two-tier network comparison

Thinking Machines' [1991 technical summary, figure 27](https://www.bitsavers.org/pdf/thinkingMachines/CM5/nov06/ConnectionMachineCM-5TechnicalSummary1991.pdf)
shows a SPARC processor, data and control network interface and four
vector units with dedicated memory paths. The two networks have
different roles, including support for global operations on the
control network. Inspect [`cm5_vector`](../hpc-node-comparison/README.md)
for that node option. The single Clos fabric below covers a configured
communication pattern and leaves control collectives out.

Public sources retrieved 2026-12-13.

## Configured comparison

The scenario uses 16 rows of eight compute racks and two leaf racks,
1,024 single-NIC computers, 32 configured 64-port leaves and a 16-spine row.
The model retains 176 racks, 160 patch panels, 2,048 logical connections,
4,096 physical cables (a patch/trunk/drop path per computer plus 1,024
leaf-to-spine cables) and 4,096 installed optics.

The reusable [`libraries/topologies/showcase_clos.v`](../../../libraries/topologies/showcase_clos.v)
topology and [`libraries/devices/showcase_clos_devices.v`](../../../libraries/devices/showcase_clos_devices.v)
device library express all wiring with parameters and `generate`; leaf uplinks
reuse the shared rotating-tier mapper. Patch-panel positions follow the
original's decimal-text endpoint order through a constant permutation module.

Hardware is configured generic hardware copied from the original intent
(1 Gbit/s SFP, LC duplex, 2-strand fiber, source cable lengths): no vendor
product, link protocol (ports are medium-only `optical`), chip inventory,
electrical lane map or device geometry is asserted.
Tcl supplies the original row layout, rack coordinates, rack units and one
reachability domain over every computer NIC. Connector positions and device
world geometry remain unknown, so validation reports cable reach as unassessed.

```sh
computwin validate examples/designs/showcase-cm-5/design.v
computwin build examples/designs/showcase-cm-5/design.v -o /tmp/showcase-cm-5.graph
computwin inspect /tmp/showcase-cm-5.graph
```


## Measured resource budgets

Measured on the canonical gate host (galatheus/epyc (linux x86-64, 96-CPU pod), 2026-10-18), serial, with the
RT-ARCH-143 stage probe. Each wall-clock value is at least 4x the worst release
(gate profile) need and 2x the worst debug need, and `resolution_seconds` is at
least 4x `elaboration_seconds`. Earlier values that already meet the rule are kept.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 18.0 s release, 17.6 s debug | 300 |
| `constraint_seconds` | 300 | Tcl child 0.54 s release, 0.50 s debug | 300 |
| `resolution_seconds` | 300 | 22.0 s release, 33.1 s debug; 4x elaboration | 400 |

A smaller budget still rejects as a resource limit.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/showcase-cm-5.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/showcase-cm-5/design.json` passes.
