# CompuTwin vision: one physical model from site to die

> **Document status:** This is the product direction, not a capability or
> authority contract. What works today is in the
> [agent CLI guide](agent-cli-guide.md) and
> [known limitations](known-limitations.md); the v1 definition of done is at
> the top of the prioritized list. Targets below are
> labeled as targets and must not be quoted as release evidence.

## The problem

A computer system is physical at every scale. A datacenter is halls, rows,
racks, cables, patch panels, power feeds and bus bars. A board is the same
thing smaller: connectors, traces, regulators and power planes. A package and
a die are smaller again: balls, pads and the chip's own logic. Today each
scale lives in a different tool with a different model, so the questions that
cross scales go unanswered: which cable does this die's link leave the rack
on, what loses power if this PDU or this regulator fails, can every board
still be reflashed when its data link is down.

Within one scale the state of the art is often spreadsheets, tribal knowledge
and cut-sheets passed between teams. Design errors propagate silently, every
change is a leap of faith because nothing simulates it first, bills of
materials and cable schedules are transcribed by hand, and the as-built
system drifts from the design within weeks.

## The model

CompuTwin describes a system as structural Verilog bound to sourced JSON
specifications, with Tcl constraints, and builds it into one checked system
model. The model has a small set of constructs and every scale uses the same
ones ([architecture](architecture.md#one-model-at-every-scale),
RT-ARCH-799):

- **Containment** is the module hierarchy: site, hall, row, rack, chassis,
  board, package, die.
- **A connection** is a two-port module between terminals: a fiber between
  two connectors, a trace between two pins.
- **Power** is a medium on those connections: feed, PDU and bus bar at one
  scale; input jack, regulator and plane at another.
- **A reachability domain** is a set of terminals that must reach each
  other: a data plane, a management network, a JTAG or USB recovery path.
- **A die is its RTL.** The chip's own Verilog is the leaf of the same
  design, so the modeled chip and the simulated chip cannot diverge.
- **Facts are sourced.** Hardware facts come from vendor specifications with
  their source recorded. Unknown facts stay unknown and are reported as such.

One construct per concept is the point. A rule written once, such as "the
load on this element is within its limit", holds for a PDU and for a
regulator. A tool that needs separate code for each scale has two models.

## What it does today

The 0.1.0 release qualified the design side for datacenter fabrics, and
development prereleases extend it toward boards. The CLI validates and builds
a design, analyzes reachability and failures, traces physical paths, exports
cable schedules and bills of materials, and compares the design with observed
state:

```
design → gather → plan → render-artifacts
```

- **Design** saves a built system model to a local workspace.
- **Gather** ingests observed state from CSV or NetBox.
- **Plan** reconciles desired with observed. The comparison covers
  connectivity, multiplicity and exact length; it is not complete
  physical-link equality.
- **Render artifacts** writes construction artifacts as one manifest-bound
  set. It does not execute or authorize a field change. `apply` is
  reserved for a physical actuation adapter the public core does not have, and
  fails as unavailable.

The same model is served to coding agents through `computwin target`, the
Python SDK and the VS Code extension, so software for the modeled machines is
written against real topology, memory and device facts.

Failure analysis works on the built graph. Response time is measured per frozen graph and
query profile; “milliseconds” is not a scale-independent whole-pipeline claim.

## Scale evidence

CompuTwin's checked-in AI-pod fixture models 252 compute trays across 14 racks,
or 1,008 GPUs. Its `960kw` suffix is a fixture label; that source does not
author an electrical limit. The named 2GW-scale synthetic fixture
expands to 1.11 million GPUs and millions of connections. Its 97,222,656 GraphIR
edges were measured on the retired intent pipeline (2026-10); no current test
asserts that count. That fixture also does not author a power fact, so “2GW”
is a scale label, not a verified electrical result. Billion-edge operation remains a future engine target.

An example's presence and successful build do not by themselves establish a
release performance threshold or construction validity:

| Deployment | Scale | Evidence note |
|---|---|---|
| Edge modular | 48 endpoints; `90kw` is name-only | No authored power limit |
| Enterprise air-cooled | 80 endpoints; `240kw` is name-only | No authored power limit |
| GB200 NVL72 AI Pod | 252 compute trays, 1,008 GPUs; `960kw` is name-only | No authored power limit |
| GB200 Aria 800G demo | 144 trays, 576 GPUs | Separate 8-rack fixture; its count does not describe the named-960kW pod |
| DGX H100 SuperPOD | 256 GPUs | 15,872 GraphIR edges |
| Named 200MW single-hall fixture | 1,408 endpoints, 101,376 GPUs; `200mw` is name-only | No authored power limit |
| Power-capped 200MW sibling | About 11.6K GPUs | Authors a facility power cap and per-rack power |
| Named 2GW-scale synthetic fixture | 1.11M GPUs, 192 halls; no authored power fact | 97,222,656 GraphIR edges measured on the retired intent pipeline (2026-10); no current test asserts it |

A single GB200 NVL72 rack has 72 GPUs and 9 switch trays containing 18
NVSwitch ASICs, before a single external fiber is connected. At that density
no person checks a hall by hand.

The latest retained isolated measurement of the named 2GW-scale
synthetic fixture, recorded before the NVLink-incidence correction in
RT-ARCH-051, took 1,435.109
seconds and about 85.8 GiB maximum RSS on its pinned input and hardware. That
pre-correction run is historical optimization evidence, not a current count
validation or a versioned contractual performance profile.

## Targets, not claims

- The long-term graph-engine target is billion-edge operation with bounded,
  memory-mapped loading. It is not a current 32 GB/sub-second-regardless-of-size
  claim. The graph is a memory-mapped CSR; billion-edge and bounded-load targets require
  profile-specific executable performance evidence.
- Millions of
  design evaluations per hour is a future target, not a current measured claim.
  The number of variants per hour must be measured per frozen profile; sub-second
  whole-pipeline and thousands-per-hour claims are not established for large designs.
- **Iterating on the author's behalf.** For every constraint a project does
  not specify, CompuTwin chooses a value, checks the whole model and revises
  until the specified requirements hold or it shows they conflict
  (RT-ARCH-798).
- **Agents as designers.** A checked model with fast failure analysis is an
  environment an agent can search: propose a design, build it, read the
  verdict, revise. The checks, not the agent, decide what is valid.

## What CompuTwin is not

A passing check establishes only the named contracts over the supplied
inputs. It is not vendor certification, and it is not approval to purchase
equipment, issue construction work or execute a production change.
