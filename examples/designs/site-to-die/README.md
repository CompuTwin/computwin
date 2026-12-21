# Site to die

One physical model from the site down to the die (RT-ARCH-799). The engine builds and
validates it, and each acceptance case below has a test that asserts its outcome.

## The design

One site, one hall, one row and two racks. Each rack has a top-of-rack switch, a PDU and two
compute nodes. A node is a chassis (a PSU and one board). A board carries one package, and
the package carries one die. The die is a real RTL core, a counter that reports its count
over a serial lane ([`rtl/st_core.v`](rtl/st_core.v)); a management host reaches every board
over USB.

Three paths use the same constructs at every scale. Containment is the module hierarchy, a
connection is a two-port module (cable, cord, board trace, bus bar), a terminal has modes with
protocols, and the recovery path is an ordinary reachability domain.

- **Signal**: die port, ball, board trace, AC coupling capacitor (a small panel), trace,
  cage, fiber, switch port, and on to the die in the other rack.
- **Power**: utility feed, UPS, PDU, PSU, bus bar, 12 V board input, buck regulator, core
  rail, die.
- **Recovery**: management host, USB cable, board bridge, JTAG trace, die.

The power parts are real products with figures from their vendors' documents (RT-ARCH-387; the table is in
the ticket): the utility feed is a Gira SCHUKO
socket outlet on a Western Power Distribution supply, the UPS an Eaton 9PX3000IRT2U, the PDU an Eaton ESWH28, the
PSU a Supermicro PWS-802A-1R, and the cords Schurter cords (6007.0214, 3-100-363 and 6051.2043). The room is two racks on
one 16 A circuit. Every other part (switch, node, board, package, die, regulator, bus bar, rail, cable) is a configured,
illustrative part; no number of it is a vendor fact, and the node's draw (the PSU's `power` fact, 180 W, and the
switch's 60 W) is a configured load. The feed delivers the supply's nominal 230 V: the statutory upper limit of 253 V
exceeds the 250 V rating of every coupler, a coupler's 250 V being a rated voltage of a nominal system and a mode having one
range (RT-ARCH-973). The couplers are authored in `connectors.json` (`IecC13`, `IecC14`, `IecC19`, `IecC20`, `SchukoSocket` and
`Cee7Plug`, until RT-ARCH-972 makes them built-in sourced entries). A cable has a connector per end (RT-ARCH-974):
each cord states the plug and the connector its vendor documents on its two terminals (the Schurter 6007.0214 node
cord a C14 plug on end `a`, which meets the PDU outlet, and a C13 connector on end `b`, which meets the node's C14
inlet), and an entry that lists `mates_with` mates its own spelling only if it lists itself, so a cord plugged in
the wrong way round is refused by MK7 (case A19). A conductor's voltage range
starts at 0 because a vendor rates a cord by its highest voltage only; its current is judged at the low bound of the
voltage its source delivers. The cords' reach is unassessed (`verify.CableLengthFeasibility`, 18 cables unassessed, as before
the parts were sourced) because the feed, the UPS and the PDUs have no positions. The manifest is
`design.json` and the source `design.v`, so `make -C examples` validates it and the native
corpus runs its laws on it. `die-rtl/design.json` is one directory level down, so neither sweep reads it; the
acceptance tests run it.

## The cases

[`cases.json`](cases.json) has one entry per acceptance case A1 to A19 (A15 to A18 are the capacity cases of RT-ARCH-387's power half; A19 is the wrong-way cord of RT-ARCH-974). A
case is a variant of the reference with exactly one fault (a find-and-replace on one file,
applied to a scratch copy), the commands to run, the fixed `target` outcome, a `status` and
the outcome `today`.

- `pending RT-ARCH-NNN` means the tool does not yet give the target. The test asserts the
  exact outcome it gives today (exit status and the distinctive part of the message).
- `pass` means the test asserts the target outcome.

Today the specifications all read, the Tcl property `RT_REFERENCE_DESIGNATOR` is registered, a
cord ends on the utility feed, the UPS and the PDU, the computer's power inlet and USB port take no
`logical_index`, and the coupling capacitor joins the traces on either side of it. The management
host is a free-standing machine in the hall, so `constraints.tcl` sets no rack unit on it, and its
four USB terminals carry no `logical_index`, like the nodes' (a terminal that carries only USB needs
none; one that carries data does). The host is a `computer`, which does not forward; it carries a USB
hub part (`site-to-die.usb-hub.v1`, a `component` inside `st_mgmt` with `forwarding: all_ports` and
four USB terminals) and its `usb0` to `usb3` are exported from that hub. The recovery interfaces (the
host's, the rack's, the node's, the board's and the bridge's USB, the bridge's clock, reset and JTAG
interfaces, and the package's and die's JTAG pins) are not `required`: a removed recovery cable or
JTAG trace is an obligation of the `recovery` domain, which names the hop that failed, not a
required endpoint. The same holds for the data link: the NIC interfaces of the node, board and
connector cage and the switch's port interface are not `required`, so a server that loses its
fiber fails the `data` domain with the same message form as a die that loses its JTAG trace (a test
compares the two). The bridge forwards between its USB port and its JTAG pins. The `recovery`
domain is a reachability domain over the host's USB terminals, the nodes' USB terminals and each
die's four JTAG pins (a domain is a set of terminals of any part), and the connector cage says
`forwarding: all_ports`, because the signal path crosses it. The unmodified reference validates and
builds. A9 and A10 run on the smaller [`die-rtl/`](die-rtl/design.json)
design, which has no rack and no constraints, so they reach the real RTL itself. The RTL module is
marked `blackbox`, so the engine keeps its ports and binds them to the specification; A9 and A10
are `pass`. A7 is `pass`: the switch port's connector is changed to `Mpo12` and the tool refuses
to mate it with the fiber's `LcDuplex`. A4 and A5 are `pass`: a power range that does not fit is a failed
`validate` row, `P2:PowerLinkCompatibility`, and so is a connector that does not mate
(`MK7:ConnectorMating`) and a load downstream of a terminal over its limit
(`P1:DownstreamPowerBudget`). Each pair is asserted on its rule identifier; the message form is the
second comparison (paths, numbers and connector names taken out, and the "exported as" note only
where the test says so).

A6 is `pass`: the `power` domain is the feed's output and every die's supply pin, and the UPS, the
PDU, the PSU and the regulator say `forwarding: all_ports`, so power passes through them as a path
passes through the cage. `simulate --fail-vertex` on a device path (the PDU, then a board's regulator)
removes every vertex the device and its parts own and lists the members of the domain that lost the
source they reached before, down to the dies. The feed is the domain's source because its terminal is
on an `output` interface; a domain with no output member is symmetric and loses the members left alone.

A2 and A3 are `pass`: a PDU input and a regulator output are given a current limit below the load
behind them and `validate` fails with one rule, `P1:DownstreamPowerBudget`, and one message form at both scales (`downstream power budget at
<terminal>: the load behind it, <mW>, draws <mA> at <mV>, over its <limit> mA limit`). The load is the
`power` fact of the parts downstream (a part that states none passes on what its outputs supply), over the
low bound of the mode's voltage range, where a constant-power load draws most; the PDU's two PSUs and the
switch are 420 W (2100 mA at the PDU's 200 V), the die 13.5 W at 855 mV is 15790 mA. The die rail's current limit is
16 A in `package.json`: it was 15 A, which the die's own draw at the low bound exceeds, so the illustrative
limit was raised rather than the check relaxed. A supply output (the feed's, the UPS's, the PDU's, the
PSU's and the regulator's) is not a `required` endpoint, so a removed cord or rail is reported at the
load that lost its supply (the PSU's AC input, the die's supply pin) and not at the source that now
feeds nothing.

A15 to A17 are `pass`: the capacity of three places the vendors' parts add, each one milliamp under what its load draws, and
each fails with the same rule and message form as A2 and A3. An outlet of the PDU (A15, limit 899 mA against a node's 180 W,
900 mA at the PDU's 200 V; paired with A16), the cord on it (A16, rating 899 mA) and the input of the UPS (A17, limit 3652 mA
against the two PDUs' 840 W, 3653 mA at the supplied 230 V); at the exact boundary (900, 900 and 3653 mA) each design
validates. A18 is `pass`: a designer's circuit budget (`RT_POWER_MEMBERS` and `RT_MAX_POWER_MILLIWATTS` on the first rack, its two
PSUs capped at 359999 mW against their 360 W) fails by name, a derating under what the equipment is rated for.
A19 is `pass`: the PSU inlet and the node's `ac` terminal are spelled `IecC13` instead of `IecC14`, so each node cord's C13 connector end
(end `b`) meets a C13 face, and MK7 refuses every node cord (four, two racks of two nodes) with one message that names the cord, its end, both
connectors and that they do not mate; the same fault on a two-device design (`tests/fixtures/verilog/cord-ends`, a plug end on a plug face) fails
with the same rule and message template (RT-ARCH-974).

A8 is `pass`: the receptacle's contact 1 is changed to `d_plus` where the plug it mates has `d_minus`, and the cable-end mating check of A7 fails with the contact named. A11 is `pass`: the table's function for ball B2 is changed and `validate` names the ball.

A1 and A13 are `pass`: the trace carries a length like a cable (exact, or unknown with its reason, persisted in the system model and printed by `trace`). A12 is `pass`: a recovery cable is removed (three of the four host-to-rack cables remain) and the
`recovery` domain's hop obligation fails with the template a NIC that is cut off from its domain
gets (`hop domain domain:recovery: required terminals ... are unreachable (not a finite hop
distance)`).

## The ratchet

When work lands and a pending case's outcome changes, the test fails and says so. Then either
promote the case to `pass` (its `target` never changes), or, if it now stops at a different
unsupported construct, re-pin `today` to the new outcome. A case is never demoted and no
test is weakened. Run it with:

```sh
cargo test -p fabric-cli --test integration_5 -- verilog_site_to_die
```

## Vocabulary

The specifications are format `computwin.specifications.v1` (RT-ARCH-387, RT-ARCH-744,
RT-ARCH-799). The reader accepts that format only; any other is rejected naming the version found and the one accepted.
These follow the approved design choices in the ticket.

Read today:

- Power direction is the Verilog port direction: a power-out terminal is on an `output`
  interface, a power-in terminal on an `input` interface. There is no `role` field.
- Protocol `power`, with the flat mode fields `voltage_min_mv`, `voltage_max_mv` (both, or
  neither on a non-power mode) and the optional `current_limit_ma`. Serial protocols (`jtag`,
  `uart`, `spi`, `i2c`, `i2s`, `sd`) are ordinary protocols; nothing treats one specially.
- Power conductors (cords, bus bar, board rail) are `copper` or an `internal_link`; there is no
  `power` medium. Their current rating is the fact `current_rating` (unit `milliamps`), beside
  `length`.
- A link or cable that carries power joins an `output` to an `input`, the source's voltage range
  lies within what the load accepts (at the terminal and at every wrapper that exports it) and
  within what the conductor is rated for; the failure names both terminals and both ranges. A
  wrapper's power mode must agree with the terminal it exports in the direction power flows.
- Parts that are neither compute nor network (utility feed, UPS, PDU, PSU, regulator, bridge
  chip) have kind `component`.
- A cable or cord ends at a terminal of any part (RT-ARCH-799): the utility feed, the UPS, the PDU
  and the computers' power inlets. A terminal of a computer or switch that carries only power,
  USB or a serial protocol needs no `logical_index`; one that carries data still does.
- A panel is a pass-through part: the coupling capacitor `site-to-die.cap.v1` has electrical
  connectors, joins the traces on either side of it and is not rack inventory (it is inside a
  computer).
- A reachability domain is a set of terminals of any part and protocol: the `recovery` domain
  names USB terminals. A part that forwards says so with `forwarding: all_ports` (the connector
  cage and the management host's USB hub do), and a path passes through a part only if it does.
- The design-authored connector catalog, [`connectors.json`](connectors.json) (RT-ARCH-740): a
  `connectors` array in a specification file extends the built-in catalog, and the USB plug and
  receptacle mate through `mates_with`, provided the contacts they describe agree (case A8).
- A package terminal's id is its ball and its function is the child port it exports. The vendor
  pin table [`vendor/st-package-pins.csv`](vendor/st-package-pins.csv) (columns `ball,function`;
  the function is the exported child port; `#` lines are comments) is a manifest side input,
  `vendor_pin_tables`, keyed by the specification id of any part. `validate` compares it with the part's
  terminals and names every pin that disagrees (case A11); a design that supplies none is told its
  pins were not compared. The table is an illustrative fixture for this design, not a vendor pin
  table, and no ball or function in it is a vendor fact.

- `RT_REFERENCE_DESIGNATOR` assigns a unique reference within the board to each designated
  instance. [The constraints](constraints.tcl) assign `U1` to the package, `C1` to the coupling
  capacitor and `J1` to the cage. Board pin IDs are terminal IDs.

[`die-rtl/design.json`](die-rtl/design.json) lists the shared [`package.json`](package.json)
for the package and the die, so its pin map is the reference design's.

The die RTL is read by the pinned Yosys with
`yosys -p "read_verilog rtl/st_core.v; hierarchy -check -top st_core"`.

## Compare the saved design with the routed board

Run from the repository root. These commands read the fixed wiring in
[st-board.dsn](board/st-board.dsn) without invoking a router.

```sh
d=$(mktemp -d /tmp/site-board.XXXXXX)
b=examples/designs/site-to-die/board/st-board.dsn
computwin build examples/designs/site-to-die/design.v -o "$d/site.graph"
computwin trace "$d/site.graph" \
    --from 'SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/tx' \
    --to 'SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/rx'
computwin route job "$b" -o "$d/job.json"
computwin route check "$d/job.json" "$b" --design "$d/site.graph" -o "$d/check.json"
```

The system trace crosses two packages, their boards and the fabric. The
four signal traces each use the configured `TRACE_MM` value of 25 mm. A13
replaces that fact with an unknown length and preserves the reason in the
trace. The board comparison matches all four connections. Removing the
`RX_CAP_CAGE` wire as in A14 reports `C1-b1` to `J1-host_rx` missing.

To check the copper length independently, run this negative control.
The pin pairs still match. The second command fails because the routed
`TX_PKG_CAP` track measures 4.5 mm against a 4 mm budget.

```sh
computwin route job "$b" --budget TX_PKG_CAP=4mm -o "$d/short.json"
computwin route check "$d/short.json" "$b" --design "$d/site.graph"
```

The route check leaves the saved design unchanged. This board supplies
no track-width or clearance rule, and the exchange file omits drill sizes.
Those checks remain unassessed. See the [routing contract](../../../docs/contracts/routing-harness.md).
