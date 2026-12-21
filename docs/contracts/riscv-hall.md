# RISC-V hall contract

This is the authored demo contract for RT-ARCH-521 and the implementation boundary
for RT-ARCH-520. Its population, geometry, switch capacities and adapters are
configuration assumptions, not vendor measurements. Qualification is pending.
The existing `riscv-datacenter` example and its supported consumer profile remain
supported separately.

## Population and admission

The top-level parameters are integer `ROWS`, `LEAVES`, `SPINES`, `TRAYS`, `BOARDS`
and `CHIPS`. Admit `ROWS` in {2,3,4}, `LEAVES` and `SPINES` each in {1,2,4}, and
`TRAYS`, `BOARDS`, `CHIPS` each in {1,2}. Reject every other value at native
admission; no clamping, truncated vectors or silently unused generated branches.
Each compute row always has exactly eight compute racks, plus `LEAVES` dedicated
leaf racks. One leaf switch occupies each leaf rack. `SPINES` additional racks,
each containing one spine switch, belong to a separate hall-end network row.
There is one hall, `ROWS` compute rows and one network row.

Let R=ROWS, L=LEAVES, S=SPINES, T=TRAYS, B=BOARDS, C=CHIPS.

| Quantity | Formula | Full | Changed rows | Developer |
| --- | --- | ---: | ---: | ---: |
| Parameter tuple (R,L,S,T,B,C) | | 4,2,2,2,2,2 | 3,2,2,2,2,2 | 2,1,1,1,1,1 |
| Compute racks | 8R | 32 | 24 | 16 |
| Leaf racks / switches | RL | 8 | 6 | 2 |
| Spine racks / switches | S | 2 | 2 | 1 |
| Total racks | R(8+L)+S | 42 | 32 | 19 |
| Trays | 8RT | 64 | 48 | 16 |
| Computers / boards / NICs | 8RTB | 128 | 96 | 16 |
| Chips | 8RTBC | 256 | 192 | 16 |
| Cores and local memory banks | 128(8RTBC) | 32768 | 24576 | 2048 |
| Board-to-leaf cables | 8RTB | 128 | 96 | 16 |
| Leaf-to-spine cables | RLS | 16 | 12 | 2 |

All profiles use the actual fixed 16×8, 128-core chip. Reuse the pinned
[mesh128 contract](../../specifications/riscv/mesh128-contract.json), source
revision `46f0967e4d85190850dafd8bfb44af4afe7aaea7`, and the existing board,
computer, tray, root, NIC, bridge and attachment specifications without changing
their meaning. The standalone adapters remain functional assumptions: stopped
host bank access is not an implemented physical PCIe endpoint or coherent memory.

## Endpoints and ports

A network endpoint is one board NIC, exported as the owning computer's scalar
`network` interface / `network0` terminal. Computer and board interface exports
are aliases of that NIC, not extra physical connections. A tray or rack does not
aggregate or switch traffic. Hall compute racks must use a new wrapper without
the old demo rack's `network_switch`; there is no ToR tier or implicit gateway.

Use new versioned hall specifications for physical datacenter/hall/row/rack
containers and leaf/spine switches. The old rack specification permits a
`datacenter` parent and exports ToR ports, so it cannot describe a hall rack.
Hall racks permit row ownership; reused trays still permit rack ownership.
Switch roles are explicit `switch_tier: leaf` and `switch_tier: spine` in the
admitted specifications, never inferred from path spelling.

Each leaf has fixed `network[35:0]`, mapped in ascending bit order to terminal
IDs `network0` through `network35`. Ports 0..31 are reserved for boards and
32..35 for spines. Each spine has fixed `network[15:0]`, terminals `network0`
through `network15`, all reserved for leaves. These radices (36 and 16) are
abstract authored capacities, not a commercial switch claim. Reuse the demo
network mode and connector convention; bandwidth, latency and reach are unknown.

Within a compute row use zero-based rack k, tray t and board b, and define
`q=(k*T+t)*B+b`, with `0 <= q < N=8*T*B`. Connect this board NIC by exactly one
explicit cable to leaf `l=q % L`, downlink port `d=q // L`. Thus each leaf has
`N/L` attached boards (N is divisible by every admitted L). No dual homing is
claimed. Every admitted leaf is used, including the developer profile.

For row r and leaf l, connect that leaf's port `32+s` to spine s port `r*L+l`
for each `0 <= s < S`. Every leaf connects exactly once to every spine.
Unused board ports, reserved uplinks for absent spines and unused spine ports
remain unbound; they must not be repurposed.

The maximum board population per row is 32. Consequently a leaf uses at most
32 downlinks plus four uplinks, and a spine uses at most R*L=16 ports. At the
full default each leaf has 16 board cables and two spine cables, leaving 18
ports unbound; each spine has eight leaf cables and eight unbound ports.
The developer leaf has eight board cables and one spine cable. Physical port
oversubscription, duplicate bindings, missing required cables, leaf-leaf,
spine-spine, NIC-spine, cross-row NIC-leaf and direct inter-board network cables
are invalid. No throughput oversubscription ratio can be calculated from these
unknown rate facts. Native structural checks and consumer policy must establish
complete adjacency independently of authored names or vector sizes.

## Routing and failure behavior

Transport retains the captured physical links, internal functional attachments
and typed interface-export aliases. Switch forwarding between admitted ports
is the existing programmable functional transport abstraction, not Ethernet
switch RTL, packet timing, congestion or live failover.

For different boards attached to the same leaf, forward directly through that
leaf. For distinct leaves, whether in the same or different compute rows, route
source NIC → source leaf → one spine → destination leaf → destination NIC.
Within one board preserve its existing root/adapter transport. Inter-row routes
must traverse exactly one spine and two leaves. Compute adapters, chips and
unused switch ports cannot supply a transit bypass.

Choose shortest available valid paths, with deterministic tie breaking by the
lexicographic tuple of admitted port identities (owner identity, component ID
when present, terminal ID), using only captured identities and edges. Identity
spelling may change which equal-cost spine wins; it cannot change validity.
The consumer discovers ownership through typed ancestry and specification
identity, not generated source names or a source-side route table.

The normal profile requires complete leaf-spine adjacency. An explicit fault
qualification mode may admit a declared cut cable while checking every remaining
edge against the same policy. Rebuild/seal/recapture the cut model before
planning a new run. A cut to the selected leaf-spine link can select a surviving
common spine when S>=2. A board-link cut isolates that board; loss of all common
spine paths rejects affected traffic before execution. S=1 provides no alternate
spine. No route changes occur within a capture or generation. Successful replay
of a recorded run is not proof of a newly executed failover. Qualification must
show both spine identities in actual baseline/cut executions and reject an
unreachable case; redundant wiring alone is insufficient evidence.

## Physical ownership and coordinates

Use typed containment `datacenter → hall → compute row → rack → tray → computer`
and `datacenter → hall → row → rack → switch`. The hall-end network row is a
sibling of compute rows, containing only spine racks. Classify compute rows by
their admitted contents; never count that network row as an extra compute row.
Internal board/chip/core ownership remains unchanged.

Authored world coordinates are integer millimeters via `RT_POSITION_MM` on each
rack. Set `RT_ROW` to its actual strict typed row ancestor, as required by native
placement; a spine cannot borrow a compute row label. Origin is compute rack 0
of compute row 0. X increases along rack positions, Z across rows, Y upward.
Compute rack k in row r is `(800*k, 0, 3000*r)`. Leaf rack l in that row is
`(800*(8+l), 0, 3000*r)`. Spine rack s is `(800*s, 0, 3000*R)` in the network
row. Thus the hall end advances when row count changes. Coordinate spacing,
600×1000×2000 mm rack envelopes, 42U rack capacity, 2U computers and 1U switches
are authored demo assumptions. Computer (t,b) occupies U`1+2*(t*B+b)`; each leaf
or spine switch occupies U1 in its own rack. No occupied intervals overlap.

Cable lengths, if required by native materialization, must be explicitly
configured large enough for authored geometry and labeled as demo assumptions;
20000 mm is a proposed envelope for these profiles, subject to route validation.
Native validation rejects configured stock below the straight-line lower bound
between the configured rack envelopes (RT-ARCH-754). A met bound is neither
route validation nor a reach assessment, so reach stays unassessed.
A configured length does not establish vendor reach, installation feasibility,
bend radius or measured cable length. Unknown bandwidth, timing, power, thermal
and cooling facts remain absent. No physical cable route is certified by a
functional transport path.

## Qualification resources and version boundaries

Functional qualification includes the full tuple, the changed-row tuple and
small regression profiles. It must execute compiled firmware on every discovered
core, with seeded random and boundary-crossing patterns, uneven toroidal tiles,
at least three generations and independent scalar comparison of every generation.
The full case cannot be replaced with fewer chips, fewer cores per chip, sampled
execution or replay. Full native build/seal/reopen and source-hidden real MCP
capture are also required. The current old consumer's exact ancestry and switch
specification checks must be extended by a separately pinned hall execution
profile while retaining the explicitly supported small profile.

These are budgets for hall qualifier invocations, not universal admission limits
for the existing runner. The default timeout is 3600 seconds per case; an
explicit qualifier argument may select a different timeout, and the chosen bound
must be recorded. Qualification resource bounds are 16 GiB peak process-tree
resident memory and 20 GiB temporary artifacts, to be instrumented by the hall
qualifier. Stop and report exceeded bounds as incomplete qualification;
optimizing scans, capture paging, route reuse or execution is allowed, reducing
the declared population is not. Run full cases serially and release captures
and processes between cases. Neither timeout nor memory bounds are performance
acceptance gates.

Hall qualification invocations select at most 256 chips, 32768 cores,
256×128×32768 = 1 GiB emulated local-bank storage, 1,048,576 grid cells and ten
generations. Preserve the existing 8×8 tile ABI; the qualifier chooses tiles of
at most 16 cells per core (normally 2×2, with uneven tiling exercised separately).
The existing runner instruction budget is 10 million instructions per chip per
generation, not per core. The grid cell ceiling is an outer safety bound; a run
must also fit its selected per-core tiles. Actual qualifying dimensions, budgets,
elapsed time, RSS and artifact bytes must be recorded. The minimum qualification
uses three generations and every core; bounds must not hide missing work.
Artifact paging must remain complete, never truncate to meet the bounds.

Authoring admissibility is broader than the three named
qualification profiles; all admitted combinations retain the same port and
population invariants. New incompatible capture/profile/result meanings require
explicit new versions and rejection of old versions at that boundary; do not
silently reinterpret an old digest. Qualification records exact source,
specification, profile, firmware and model identities. No performance,
manufacturability or efficiency acceptance is implied.
