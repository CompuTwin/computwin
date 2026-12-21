# Verilog design conventions

Status: decided implementation contract for RT-ARCH-120–131. This document fixes
frontend conventions and physical interpretation; it does not claim that the
production frontend or constraint evaluator is implemented. Implementation
receipts remain in the owning tickets. The post-migration wiki describes the
resulting product experience.

Use conventional structural HDL and netlist objects wherever they fit. CompuTwin
adds physical meaning through typed libraries, specifications and constraints,
without inventing replacements for modules, parameters, ports or generate.

<a id="language"></a>
## 1. Structural language and elaboration

The initial language profile is structural **Verilog-2005**. The native structural front end
reads it by default; the pinned Yosys is the reference oracle and elaborates a design with a
module outside the native subset as a whole (`COMPUTWIN_FRONTEND=yosys` forces it). Which front
end produced a model is recorded in its `evidence.tool_version`, and every elaboration logs the
front end used (and on fallback the module and construct) at `info` and, with
`COMPUTWIN_STAGE_TIMING=1`, as a `front_end` stage line.
Use the pinned version in the [production tool requirements](../../tools/verilog/requirements.txt)
as the conformance baseline; tool upgrades require conformance evidence. The native front end is
held equal to Yosys on the whole native corpus by the differential oracle
(`crates/fabric-verilog/tests/native_frontend_differential.rs`); both sit behind the
elaborated-design contract.

Supported construction includes module declarations, explicit named instances,
named parameter overrides, localparams, constant expressions/functions, named
for/if/case generate blocks, ports and vectors, concatenations, constant slices,
and continuous assignments used as attachment aliases. Use named connections
in the shipped libraries; ordinary positional bindings can be accepted by the
elaborator when they have an unambiguous interface. Require named generate
scopes for shipped library identity. Accept standard include and macro syntax
with explicit, recorded include roots and defines.

Physical attachment interfaces use `inout wire`. `input`/`output` declarations
can express typed endpoint roles where the specification supports them; they
do not simulate packets or establish physical compatibility. A vector's width
counts modeled attachments at the granularity declared by its specification.
It is neither bandwidth nor an implicit electrical lane count. Behavioral
processes, delays, state, arithmetic logic cells and signal constants on physical
attachments are outside the profile and fail explicitly. Constant arithmetic
for parameter and generate evaluation remains supported.

Use `read_verilog -defer`, apply parameter choices, then `hierarchy -check` with
an explicit top. Consume unoptimized hierarchy/netlist data and retain the source
module registry separately; do not instantiate fake library inventory to retain
unused definitions. No synthesis optimization, flattening or dead-cell removal
may erase physical inventory. Declared blackbox leaves are allowed only when
bound to a registered component/link specification; an unresolved module is an
error. This follows the existing [Yosys elaboration flow](https://github.com/YosysHQ/yosys/blob/main/docs/source/getting_started/example_synth.rst)
and its [blackbox conventions](https://yosyshq.readthedocs.io/projects/yosys/en/v0.70/using_yosys/verilog.html).

<a id="attributes"></a>
### Attributes

Physical meaning comes only from the closed `rt_` attribute namespace and the
standard `blackbox` module marker. The table below is the complete catalog of
attributes with CompuTwin meaning, by placement. It is checked against the real
elaborator by `crates/fabric-verilog/tests/frontend.rs::documented_attribute_catalog_matches_the_elaborator`.
`accepted` elaborates; `rejected` fails with the attribute's `file:line`;
`requires rt_spec` is accepted only beside `rt_spec` on the same declaration;
`captured` is retained verbatim as tool metadata with no physical meaning.

<!-- rt-attribute-catalog:start -->
| Attribute | Module declaration | Instance | Net or port |
| --- | --- | --- | --- |
| `rt_spec="example.part.v1"` | accepted | rejected | rejected |
| `blackbox` | requires rt_spec | captured | captured |
| `rt_magic=1` | rejected | rejected | rejected |
| `keep` | captured | captured | captured |
<!-- rt-attribute-catalog:end -->

- `rt_spec` binds a module declaration to one registered specification
  ([§3](#devices)). On an instance it cannot select or override a part
  (RT-ARCH-270); on a net or port it cannot name one (RT-ARCH-314).
- `blackbox` marks a leaf the elaborator does not look inside. A blackbox module may be
  the part's real RTL: its ports are kept for binding to the specification
  ([§3](#devices)) and its body, including behavioral processes, is left to
  simulation. The same file still reads as plain Verilog.
- `rt_magic` stands for every other `rt_*` name: the namespace is closed, and an
  unregistered `rt_*` attribute is rejected wherever it appears, including in
  unused library declarations.
- `keep` stands for every other attribute outside the `rt_` namespace, whether
  authored (a standard tool directive) or written by the elaborator (`src`
  source locations, `hdlname`, parameter metadata). Such attributes never
  select, add or alter hardware and are not parsed for hardware meaning.

Every rejection names the authored `file:line` of the offending construct:
behavioral processes (outside a blackbox module), delays and timing blocks, logic cells, constants on
instance attachments, unknown `rt_*` attributes, part identity outside a module
declaration, and unregistered blackboxes. A constant driven onto a module's own
attachment port names that module's declaration, where the port is authored. A
duplicate module declaration names both declarations. Two instances whose
authored paths share one canonical selector, such as instance `g` containing
`c` beside generate scope `g` containing `c` (both `g/c`), are rejected at both
instances' lines. Tool-specialized module names (`$paramod...`) never enter
instance identity: an instance reports its authored path and the authored
module it instantiates.

<a id="project"></a>
## 2. Project and library conventions

A runnable example has `design.v` and an adjacent `design.json`. The JSON is a
versioned build manifest, not a second topology language: it contains the top,
ordered HDL sources, explicit include/library roots and defines, specification
files, constraint files and build parameter choices. It may not contain devices,
connections or containment that bypass HDL. Paths resolve relative to the
manifest; reject duplicate module definitions and ambiguous registry IDs.

There is no validation scope. Each check applies when its subject exists. NIC
coverage and nonempty cabling apply when the design declares an external
network (any switch, panel, cable, connector or bundle); a design without one
keeps its NICs as optional inventory. The reachability contract is the authored
reachability domains when present; otherwise every NIC attached to at least one
cable or link must reach every other, and a NIC with no attachment carries no
pair obligation (it is a singleton domain). A design with nothing to check for
reachability gets an informational "no reachability subject" row. Required
component interfaces remain mandatory. A manifest or system model that still
carries `validation_scope` is rejected as an unknown field.

The CLI accepts `design.v` and discovers only its adjacent manifest, or accepts
the manifest explicitly. Top selection is mandatory in the manifest; there is
no heuristic based on the filename, number of modules or source order. Global
installed libraries use pinned versions/content identities. Record every input
actually read, including transitive includes, and reject undeclared source roots.

This is the baseline manifest shape (example files are implementation targets):

<!-- rt-example: manifest -->
```json
{
  "format": "computwin.design.v1",
  "top": "design",
  "sources": ["design.v"],
  "include_dirs": [],
  "library_dirs": ["../../../libraries/devices", "../../../libraries/topologies"],
  "defines": {},
  "specifications": ["devices.json"],
  "constraints": ["constraints.tcl"],
  "parameters": {"LEAVES": 2, "SPINES": 2},
  "parameter_domains": {},
  "objectives": []
}
```

A design outside the repository names the bundled libraries and specifications with the reserved
prefix `bundled:`, not a `../../..` path: `"library_dirs": ["bundled:libraries/devices",
"bundled:libraries/topologies"]` and `"specifications": ["bundled:specifications/illustrative.json"]`.
The rest of the entry is a path below the bundled tree (no `..`, no leading `/`). The tree is
`share/computwin` beside the `bin` directory of the installed package; a binary run where it was
built uses the checkout that holds `libraries/` and `specifications/`. `library_dirs`,
`include_dirs` and `specifications` accept the prefix; sources, constraints and vendor pin tables
are the design's own files and do not. Absolute paths are still rejected.

An optional `resource_budgets` object replaces individual engine resource
limits for full-scale designs: `elaboration_seconds`,
`elaboration_output_bytes`, `constraint_seconds`, `constraint_commands`,
`constraint_memory_bytes`, `constraint_output_bytes`, `constraint_pattern_bits` (default
1,000,000: the bits one `-glob` or `-regexp` selector may enumerate inside a `current_block` body)
and `resolution_seconds`.
Unknown fields and zero values are rejected. A budget only bounds work and
never adds facts. Command counts, memory/output bytes and
hierarchy depth are deterministic design limits; exceeding them fails closed as
a typed resource limit with no model published. `constraint_seconds` and
`elaboration_seconds` bound only hang watchdogs (both default to 300 seconds),
not design acceptance; they watch the Yosys process, and on the native front end
report a reader run that exceeded them. `elaboration_output_bytes` bounds the Yosys
working directory and applies only when Yosys elaborates; the native front end is
bounded by the unique-work and hierarchy-depth limits. `resolution_seconds` likewise bounds the search watchdog.
Watchdog expiry is a distinct environment failure: no verdict or model is
published, and it must not be interpreted as infeasibility or a resolution
budget rejection. A missing or non-pinned elaborator is the same kind of
environment failure (`environment_error`): the elaborator version is probed
once before the candidate search, and the failure names the executable, the
found and required versions and `COMPUTWIN_YOSYS`, without any candidate
context. Authored watchdog values replace the defaults; in particular,
small values can interrupt otherwise valid designs on a heavily loaded host.
`constraint_commands` remains the deterministic Tcl interpreter command limit.

An optional `vendor_pin_tables` array names a vendor's pin table for the specification of any part
(a package, a die, a connector cage, a board): `{"specification": "<spec id>", "path": "<csv>"}`,
relative to the manifest, one entry per specification. The file is CSV with the header
`ball,function` (`#` lines are comments). A pin is the terminal's id and its function is the child
port the terminal exports (none for a terminal that exports nothing); there are no `ball`,
`function` or `bank` terminal fields. `validate` compares the table with the specification's
terminals on every instance of the part and fails naming each pin that disagrees (a different
function, or a pin on one side only). It prints one `Pin table:` line per specification a table
names and per package specification saying whether its pins were compared; a package without an
entry is reported as not compared (other parts are not nagged: every wrapper that exports terminals
would carry the notice). CompuTwin reads no vendor-native
format and records no content hash of the file as a fact. The field is an ordinary
optional field of `computwin.design.v1`, like `resource_budgets`. The only manifest format read is
`computwin.design.v1`; any other, `computwin.design.v1` included, is rejected naming the format found
and the format accepted.

A shipped library parameter with a finite authored meaning (a product selector
such as `PRODUCT`, a population bound, a dimension range) must reject every
value outside that meaning by elaborating a named `rt_error_*` guard module in
a generate branch, as `rt_leaf_spine_links`, `rt_hypercube_links` and
`rt_lane800_compute_rack` do. A conditional `rt_spec` selector may not fall
through to a default product for an unauthored value: that would build real
hardware under a number nobody authored. The guard name is the diagnostic;
tests check it by name. Contract addition (RT-ARCH-125, 2026-10-20): during a
search over `parameter_domains`, a candidate whose elaboration fires an
`rt_error_*` guard is rejected as an infeasible candidate, with the guard named
in its rejection. It is never an authoring error and never ends the search; when
every candidate is rejected, the result is an infeasibility proof. Without
domains there is no search, and a fired guard remains an error in the authored
input. Any other elaboration failure keeps its own outcome.

Canonical homes are `libraries/devices/`, `libraries/topologies/`,
`specifications/` and `examples/designs/<name>/`. `crates/` owns production
frontend/engine code; example directories do not contain a second engine.
Specifying a library root permits only modules resolved from that declared
library; the engine records the files it loads. There is no implicit search of
the working directory or an unversioned user-global library.

<a id="format-identifiers"></a>
### Format identifiers

Each file type has a fixed v1 identifier. A native build reads
`computwin.design.v1` and `computwin.specifications.v1` and writes
`computwin.model.v1` in `model.sqlite`. Its seal identifies itself as
`computwin.model-integrity.v1`. Historical JSON system models use
`computwin.system-model.v1`, and historical GraphIR archives use graph
format 1. The same v1 convention applies to `computwin.fabric-def.v1`,
the development contract, receipts, digests and encodings.

- A reader accepts that one identifier and nothing else. Any other value, a different version or
  another product's name included, is rejected with one message form that names the format, the
  version found and the version accepted: `unsupported <what> format: found <found>, accepted
  <accepted>` (`fabric_model::format_id`).
- A schema change edits the format in place. The same commit updates every in-repo user of it:
  readers, writers, examples, templates, fixtures, libraries, generated bindings, clients and
  tests. There are no version bumps, no second reader for an older shape, no version ranges, no
  optional field added under an existing version and no written version chosen from the design's
  features.
- There are no migrations and no on-load converters. A file written before the change is
  rebuilt from its source.
- A version number that appears in an identifier is therefore always `v1`; a test per format
  family shows that `v1` is read and that any other version is rejected with the common message.

<a id="devices"></a>
## 3. Component libraries and pinouts

Use ordinary modules for device wrappers and reusable internal composition,
and declared blackbox modules for known leaves. Bind a module declaration to
one versioned component specification using the standard attribute syntax
`(* rt_spec = "catalog.component.revision" *)`. `rt_spec` is a CompuTwin library
convention, not an IEEE property. The owning schema rejects unregistered
`rt_*` attributes. The selected specification determines component kind; HDL
module names are never parsed for hardware meaning. `rt_spec` is accepted only
on a module declaration: an instance cannot select or override its part, and
`rt_spec` on a cell is rejected (RT-ARCH-270). A different manufactured pinout
is a different module bound to a different part identity or revision.

Specification records own: stable specification identity/version/source;
component kind and physical containment roles; HDL interface names and declared
granularity; physical port/terminal IDs; exact interface-to-terminal mapping;
supported protocols/modes/lane groups; connector/optic relationships; explicit
facts with units; and permitted configurable choices. Literal values and
explicit references to declared HDL parameters are different field types;
there is no embedded expression language or inferred product capacity. Unknown
is distinct from known zero. Rich specification schemas remain typed native
schemas; JSON is the initial external serialization.

Keep logical interface names, package pins, device connectors and constituent
lanes distinguishable. A connector cage, transceiver and optical termination
are separate facts when modeled. A wrapper may expose an entire protocol link
or individual lanes; the specification declares which. Exact pin maps bind
those interfaces to physical IDs. An unbound selectable interface must declare
its allowed port pool; it is not permission to choose any device port.

A computer or switch terminal that declares `logical_index` is a logical port: a port of the network
that coverage and reachability enumerate, ordered by the index (RT-ARCH-799). A terminal that
carries only power, USB or a serial or debug protocol (`jtag`, `uart`, `spi`, `i2c`, `i2s`, `sd`)
may omit it: a power inlet or a management port is an ordinary terminal that a cord or cable can end
on, and nothing numbers it. A terminal that carries any other protocol, or none, must declare an
index, and one that forgets it is an error. A terminal with an index is a port whatever it carries.

A configured computer or switch terminal with `logical_index` may declare
`topology_direction`: `up`, `down`, or `fabric`. This preserves the system
model's topology hint and is independent of HDL `input`/`output`/`inout`, link
protocol, and physical pin direction. Omission retains the existing `Fabric`
hint; no role is inferred from names or neighboring devices. Configure the hint
in the selected specification when a topology needs it. It does not impose a
wiring constraint or change the device's vendor capabilities. Persisted output
must retain the hint of the exact configured terminal.

A part whose terminals are a run of identical ones (a chassis spine with thousands of ports)
declares a terminal template instead of listing every terminal (RT-ARCH-744):
`"terminal_templates": [{"id": "p", "ports": {"parameter": "PORTS"}, "modes": ["eth100"],
"connector": "LcDuplex", "topology_direction": "fabric"}]`, and the interface that carries the run
binds it, `"binding": {"kind": "template", "template": "p"}`; exactly one interface binds a template,
and an interface naming a template the specification does not declare is an error. `ports` is a
literal or one parameter, `{"literal": 4}` or `{"parameter": "PORTS"}` (a missing parameter or a
parameter that is zero is an error naming the specification and the parameter), and the count is at
least 1. Binding an instance generates the terminals `p0`, `p1`, ... in order, each with the stated
modes, connector and topology direction and `logical_index` equal to its ordinal (counted on from the
runs before it, so two runs never share an index), and the interface binds them in order; the HDL
port width must equal the count. A bound specification lists ordinary terminals, a `fixed` binding
and no template, and the generated terminals are validated like fixed ones (unknown modes, duplicate
ids and a repeated template id are errors). Expansion happens once per specification and parameter
binding. A load-time check expands one port of each run. A part with a template is outside the native
partial refinement, like any other uncovered capability. A panel whose position count follows a
parameter is not served yet.

A run of lane faces in cages with installed optics (a switch of N OSFP ports, each two 4-lane
faces) adds two optional blocks to the run (RT-ARCH-814 step 4b.3i-templates):
`"faces": {"per_port": 2, "lanes": 4}` and `"cage": {"id": "cage", "form_factor": "OSFP",
"capacity_bps": 800000000000, "slice_capacity_bps": 100000000000, "lane_mapping_unknown": "...",
"transceiver": {"id": "xcvr", "catalog_ref": "...", "part_number": "..."}}` (`transceiver`,
`catalog_ref` and `part_number` are optional). Numbering: port `n` of a run `<id>` has the faces
`f = n * per_port + j`; face `f` is the lane group `<id><f>` of the terminals `<id><f>_<y>` for
`y` in `0..lanes`, each with the run's modes, connector and direction, and `logical_index` counts the
terminals on across the runs; the interface that binds the run gets the terminals in face order
then lane order (HDL bit `f * lanes + y`). A cage `c` is the partition `<cage.id><c>` with one slice
per terminal of its faces in order, and (with `transceiver`) the installed optic `<transceiver.id><c>`
with `port_index` `c` and `port_label` `c + 1`; `c` counts on across every run with a `cage` block in
specification order, all of which use the same `cage.id` prefix. By default a cage is one port of its
run. With `"faces_per_cage": n` in every cage run's (identical) block, the faces of those runs are
packed `n` to a cage in order, so a switch with an odd number of down faces and as many up faces has
one cage holding its last down face and its first up face; the faces must fill whole cages. A cage
whose slices do not add up to `capacity_bps` is an error naming the run, and a generated id that
repeats an authored or another run's terminal, lane group, partition or transceiver is an error
naming both. A run generates only populated ports; a bare cage (a partition with no optic) is not
generated, and a lane face needs an installed optic or a sourced electrical cage connector.

A rack declares no terminals (RT-ARCH-814 decision 26). Physical structure is a containment
hierarchy; the connection graph is topological, between part terminals through cables; a container
(site, hall, row, rack) is never a node of the connection graph. A rack specification states what the
rack is (kind, facts, geometry, containment) and nothing about terminals: its HDL ports are
transparent, exactly as the ports of a hall or a row are, and the net a port bit is on reaches
whatever the design's own wiring says. Verilog forces a wire through the ports of each enclosing
module; that is syntax, and the specification does not restate it. A rack specification with
`terminals`, `interfaces` or `terminal_templates` that is not empty is an error ("a rack declares no
terminals: remove its `interfaces` from the specification (its boundary is derived from the design's wiring)", naming each
field that blocks; an empty list or map declares nothing), and a rack never restricts the modes of a port
behind it (the `modes` of a rack, which only those terminals used, are inert). The one check on a rack's boundary is derived from the
wiring, once per rack module type: every port bit of a rack must reach, inside the rack, exactly one
terminal of a specified part or one other port bit of the same rack (a feed-through); a bit that
reaches nothing, or more than one thing, is an error naming the rack module, the port and the bit. A
device (computer, switch) is different: its face is what it exports, and its `export` entries stay
authored and checked against the wiring.

A passive panel with lane faces on both sides may wire lanes across faces: its `shuffle` mapping
lists, for every front lane in face order, the back lane (face-major) it reaches, and the pair of
sides must have equal face counts and widths. A mapping that moves every face intact onto one face
is lowered as a face shuffle; any other mapping is lowered as `{"type": "lane_shuffle", "lanes": N,
"mapping": [...]}` on the persisted panel, and the physical route of a lane follows it exactly.

Current native lowering accepts the following:


- complete-link interfaces;
- lane groups on optic and panel lane faces (`verilog_lanes`);
- device port breakouts (`verilog_breakouts`): the parent and each branch stay
  distinct ports. Concurrent parent/branch use, branch protocol mismatch and
  branch rate oversubscription are rejected at compile and on reopen. A
  capacity partition that touches a breakout must list exactly its ordered
  branches;
- pin and bus interfaces on internal components, where every attachment is an
  explicit internal link and a bus uses a shared-bus link.

- cable harness breakouts (RT-ARCH-105): a cable specification with
  `breakouts`, exactly one lane group as its common face, branch faces and an
  authored `cable.assembly.strands` map lowers to one typed cable assembly.
  Each breakout names one common lane and the branch it reaches, and must
  equal the active legs the strand map carries between catalogued active
  pairs. Every position of every face belongs to exactly one strand. The
  harness owns no mate key; each carried lane is one connection whose single
  physical segment is the harness.
- multi-lane harness branch faces (RT-ARCH-122): the common face is the one
  lane group that holds every breakout upstream; any other lane group of the
  harness is a multi-lane branch face, and an ungrouped terminal is a
  single-pair branch face. A strand end names a face by its lane-group or
  terminal id. A breakout names the exact branch lane it reaches, and the
  declared (common lane, branch face, branch lane) triples must equal the
  carried legs, so a lane permutation inside a branch face is a manufacturer
  fact, never lane order. Each branch lane face mates one whole device face
  lane i to lane i, or stays wholly dark (typed unmated) when its interface is
  optional. A rotated, partly mated or face-spanning branch is rejected.
  Executable fixture: `tests/fixtures/verilog/multilane-harness/` (MPO16 to
  two MPO8 faces), proved by
  `crates/fabric-engine/tests/verilog_multilane_harness.rs`.
- direct-attach copper harnesses (RT-ARCH-105 schema 2): `cable.medium:
  copper` lowers to a `copper` assembly only on a connector in the cited
  electrical contact catalog (`crates/fabric-model/src/electrical_contacts.rs`,
  `computwin.electrical-contacts.v1`): `QsfpDd` (QSFP-DD MSA HW 7.1 Table 1),
  `Osfp` (OSFP MSA 5.22 Tables 15-2 and 15-3), `Qsfp` (SFF-8679 1.9 Table 6-1)
  and `Sfp` (SFF-8419 2.0a Table 7-1). Every entry carries its document,
  revision, section and table, and its SFF-8024 identifiers. Electrical lane
  `i` of an `n`-lane connector is positions `i` (Tx pair) and `n+i` (Rx pair).
  The catalog records only lanes and contacts. The near-to-far wiring is the
  authored strand map, because no cited specification defines copper breakout
  wiring. An OSFP breakout must split lanes along a Table 15-3 grouping. A
  connector without a cited contact list (for example `OsfpXd`) is rejected
  by name as a citation gap. A device face with no installed transceiver is a
  bare cage only when every lane connector is the cited cage of its capacity
  partition's form factor, and the specification layer pins the cited lane
  count of each cage lane group. Executable fixture:
  `crates/fabric-engine/tests/verilog_copper_harness.rs`.
- two-ended direct-attach copper cables (RT-ARCH-766): a two-ended copper
  cable may use any catalog connector, electrical cages included (`Qsfp`,
  `Osfp`, `QsfpDd`, `Sfp`), in connector mode only. Its `positions` must equal
  the profile's position count, and a fiber cable with an electrical connector
  is rejected. A multi-lane two-ended copper cable between bare cages is one
  cable with two whole lane faces (two lane groups), one link per lane
  (RT-ARCH-1004): lane `l` is the connector's active pair `l`, the cable carries the
  connector's positions split evenly over its lanes (a pair and its ground), and
  the device faces record their lanes as `faces` of their port capacity partition.
  A harness with exactly two connector ends is refused and names this form.
  Executable proof:
  `crates/fabric-engine/tests/verilog_direct_lowering.rs`.
- a plug that populates some lanes of a multi-lane face (RT-ARCH-1000) is a harness whose common
  end is the plug: its common lane group is the whole face, it has a breakout for each populated
  lane only, and its strand map lists only the wired positions. `cable.positions` is the number
  of wired conductors (the strand map's length, at most the plug's capacity). A lane no breakout
  names is empty: its positions are in no strand, it makes no link and no schedule row, and a
  panel path that ends on it ends there. Both pairs of a populated lane are wired, or the lane is
  refused. Every position of every other terminal is mapped. Two connector ends of one size are
  an ordinary binary cable (a plain cable with two lane faces, RT-ARCH-1004); ends of different
  sizes are this harness. Executable proof: `crates/fabric-engine/tests/verilog_authored_copper.rs`,
  `tests/fixtures/verilog/partial-plug`.
- a cable has a connector per end (RT-ARCH-974): the connector of a cable end is the `connector` of
  the cable's terminal for that end, so a cord with a C13 connector on one end and a C14 plug on
  the other states `IecC13` on one terminal and `IecC14` on the other, and a cable whose ends are
  equal states the same spelling on both terminals. The connector mating rule (MK7) tests each end
  against the face it meets, one message at every scale: `incompatible or missing connector at
  <face>: face connector <F> does not mate conductor <cable> end <end> connector <own>`. There is no
  `cable.connector`: a specification that states it is refused by name ("a cable declares no
  connector: remove `cable.connector` ...") and nothing reads it. A model author removes
  `cable.connector` from each cable specification, states the connector on every cable terminal
  (the one the specification stated before, on both terminals, when the ends are equal), removes any
  connector entry that stands in for a cord whose ends differ (one entry whose `mates_with` listed
  the faces of both ends) and lists in `mates_with` the entries each connector mates, the entry's
  own id included for a genderless connector. The cable schedule and the cut sheet name the
  connector of each end in `connector_a` and `connector_b`; the single column `connector_type` is
  refused.
- connector spellings (RT-ARCH-766, RT-ARCH-740): every cable terminal
  and mated device or panel terminal connector must be an exact key of the
  design's connector catalog, which is the built-in catalog extended by the
  connectors the design's specification files author (see
  [Design connector catalog](#design-connector-catalog)), and lowering stores
  that key. An alias of a key (another case, or `LC`, `lc_duplex`, `MTP12`) is
  rejected at lowering with the key to write. A position-only `customN` or
  `strandsN` spelling is a connector like any other: it resolves only if the
  design's catalog defines an entry with that exact name.
- panel-composed harness legs (RT-ARCH-105 schema 2 multi-segment legs): a
  harness branch may mate a panel face. The leg then hands over at that panel
  face port, and panel composition carries it through the panel's authored
  wiring and binary remainder to a device. The assembly is the first or last
  segment of that one logical connection. The carried pair joins the
  connection endpoint to the panel face port. The route validator proves the
  binary remainder from the panel crossing at that port. The remainder must
  be exactly the leg's other declared segments, carry the leg's medium and
  two-strand pair, and the leg length must equal the assembly's authored
  length plus the remainder's exact cable lengths. Cutting the assembly fails
  each of its legs once. Executable fixtures:
  `crates/fabric-engine/tests/verilog_panel_harness.rs` and
  `crates/fabric-cli/tests/verilog_panel_harness_cut.rs`.
- assembly membership (RT-ARCH-105 schema 2, reused by RT-ARCH-119): an
  assembly may own authored binary member segments through grouped `peer`
  terminals. A purchased membership assembly is one BOM unit, so its members
  derive no cable BOM row of their own (both the materializer and the trust
  contract apply this). Each member keeps its own cable-schedule row, and a
  grouped terminal is scheduled as `grouped` with no device or port.

<a id="design-connector-catalog"></a>
### Design connector catalog

A specification file may carry a top-level `connectors` array beside `components`. The design's
connector catalog is the built-in catalog extended by the entries of every specification file the
manifest lists; a design with no `connectors` array has the built-in catalog alone. Entries are
ordinary catalog data, so a JTAG header, a USB plug or an AC inlet is an entry like `LcDuplex`, with
no special case in the tool.

<!-- rt-example: connector-catalog-specification -->
```json
{
  "format": "computwin.specifications.v1",
  "connectors": [
    {"id": "UsbC4Plug", "kind": "electrical", "positions": 4,
     "mates_with": ["UsbC4Receptacle"],
     "contacts": [{"position": 0, "function": "vbus"}, {"position": 1, "function": "d_minus"},
                  {"position": 2, "function": "d_plus"}, {"position": 3, "function": "ground"}]},
    {"id": "UsbC4Receptacle", "kind": "electrical", "positions": 4,
     "mates_with": ["UsbC4Plug"],
     "contacts": [{"position": 0, "function": "vbus"}, {"position": 1, "function": "d_minus"},
                  {"position": 2, "function": "d_plus"}, {"position": 3, "function": "ground"}]}
  ],
  "components": []
}
```

The example shows only the catalog; `components` is elided to an empty array. The conventions check
supplies a switch and a computer with `UsbC4Receptacle` faces and a copper cable ending in
`UsbC4Plug`, then validates the design with the real tool.

- `id` is the exact spelling terminals and cables write in `connector`. `kind` is `optical` or
  `electrical`. `positions` is the physical position or contact count (at most 255).
- `active_pairs` (optional) lists ordered `{tx_position, rx_position}` signaling pairs. Every other
  position is unused by signaling (power, ground, shield, spare). Nothing is derived from the
  contact functions.
- `contacts` (optional) says what each position carries. `mates_with` (optional) lists other
  entries, authored or built in, with the same number of positions; mating is symmetric. Two
  connectors mate when one lists the other in `mates_with`, and the contact functions the two
  entries describe agree; equal spellings mate only when the entry lists no `mates_with` (a built-in
  such as LC, or an authored entry that states no mate) or lists itself, because an entry that
  lists `mates_with` states its whole mating set: a plug that lists only its receptacle does not
  mate another plug, and a C13 connector that lists only the C14 does not mate a C13 (RT-ARCH-974;
  write the entry's own id in `mates_with` for a genderless connector). The one mating test runs wherever two
  connectors meet: a cable end on a face, and an internal link or board trace end on a terminal (an
  end that declares no connector, such as a soldered trace, makes no claim). The failure names the
  terminal, its connector and the conductor's, and names the contact only for a pair that lists each
  other as mates. When exactly one of two listed mates describes its contacts they cannot be
  compared and the pair is refused (`contact table missing: ...`); when neither does, nothing is
  compared and the listing decides (RT-ARCH-740, RT-ARCH-799).
- An entry may repeat a built-in name only as exactly that built-in profile, optionally adding the
  `mated_pair_loss` of the optical loss budget (below); any other use of a built-in name is an
  error. Two entries whose names differ only in case, an entry defined twice
  (in one file or in two) and a `mates_with` that names no entry are errors.
- Errors name the specification file as written in the manifest and the entry:
  `devices.json: connector `UsbC4Plug`: contact position 9 is outside the 4 positions`.
- The built model records the authored entries (`authored_connectors`, sorted by id, absent when
  there are none), re-checks them whenever it is read, and the trust root admits a model only
  against the catalog its own entries produce.

- Lane `j` of an authored connector is `active_pairs[j]`; there is no separate lane map. A ground
  is a contact whose function is exactly `ground` (there is no `grounds` list). A near miss such as
  `gnd` is rejected by name, a position an active pair uses may not be a ground, and where two
  listed mates both describe a position, a ground mates a ground
  (`connector `Hdr2`: ground contact 4 of Hdr2 mates Hdr2s contact 4, which is shield, not
  ground`).
- An authored electrical entry is a connector like a sourced cage: a bare cage face of a device
  (its capacity partition's `form_factor` is the entry's own id), a panel face, a two-ended copper
  cable, and the common end or a leg of a copper harness breakout all name it as they name `Qsfp`.
  A multi-lane two-ended copper cable between bare cages is one cable with two whole lane
  faces for authored entries as for sourced ones (RT-ARCH-1004; lane `l` is active pair `l`).
  Executable fixtures: `crates/fabric-engine/tests/verilog_authored_copper.rs`,
  `tests/fixtures/verilog/authored-copper`.

<a id="optical-loss-budget"></a>
### Optical loss budget (RT-ARCH-817)

Every fiber link between two device terminals is assessed against the loss budget and the reach of
its two ends. Loss is whole millidecibels (mdB) and lengths are whole millimeters or nanometers;
nothing is a float and nothing is defaulted. A value is either stated by the part that owns it or
unstated, and unstated is never zero.

Vocabulary (formats stay v1; each field is optional and absent means unstated):

| Where | Field | Unit | Meaning |
|---|---|---|---|
| fiber `cable` | `attenuation` | `millidecibels_per_kilometer` | attenuation of this cable stock, for the wavelength its source names; refused on copper |
| `panel` (adapter panel, shuffle part, breakout cassette) | `mated_pairs` | 1 or 2 | mated pairs a lane crosses: 1 for an adapter (cable, adapter, cable is one pair), 2 for a part with fiber inside (one pair per face) |
| `panel` | `internal_loss` | `millidecibels` | loss inside the part beyond its pairs; `0` must be written |
| optical `modes` entry | `max_channel_insertion_loss` | `millidecibels` | most loss the optic of this mode accepts; the mating at the optic itself is not counted |
| optical `modes` entry | `reach` | any length unit | longest fiber run the optic supports |
| connector catalog entry | `mated_pair_loss` | `{millidecibels, source}` | largest insertion loss of one mated pair of this connector grade |

A built-in connector has no loss unless the design's catalog states it. A design states it by
repeating the built-in entry with `mated_pair_loss` (same positions and active pairs, nothing else
changed), or by authoring a grade: an entry such as `Mpo12LowLoss` with `mates_with: ["Mpo12"]`
and its own `mated_pair_loss`, which a panel face then names in its terminals' `connector`. A
crossing is charged at the connector named by the face of the cable end that meets the panel: one
pair for an adapter (both faces the same connector), the front and the back connector for a part
with two pairs. `max_channel_insertion_loss` and `reach` are refused on a mode that is neither of
the `optical` protocol nor carried by a terminal with an optical connector. Values are literals or
an explicit `unknown`; a parameter cannot supply them.

Sources: every loss value is covered by its component's `source` (the connector entry's own
`source`). The source either cites the standard clause or datasheet (a `reference` that is a URL
and a `revision` that holds the retrieval date as `YYYY-MM-DD`) or says the value is configured
intent: the source `title` starts with `Configured`, as every configured hardware fact says it.
A source that does neither is refused when the specification is read. Nothing in the repository
states a loss value without one or the other; a test scans every specification file for it.

The check runs on the finished model, over the one physical route walk the engine already makes.
Per link: loss is the sum over cables of length times attenuation, rounded **up** to the next
millidecibel per cable (a budget check never rounds in a link's favour), plus the passive
crossings (pairs at their connector loss, plus the internal loss); length is the sum of the
cables' own `length` facts (never a routed length); the limits are the smaller
`max_channel_insertion_loss` and the smaller `reach` of the two ends. Three states: **within
budget** (every term stated, loss and length at or under the limits; the margins are reported),
**over budget** (the stated terms alone exceed a limit, true whatever the unstated terms are), and
**unknown** (not over, with at least one term unstated; never reported as passing and never an error
by itself). A design with no loss facts builds exactly as before and reports every optical link
unknown. Links with the same ends, parts and cable lengths are one path class; the result is one row
per class with the link count, state, loss, length, budget, reach, margins, the contribution of each
component, the unstated terms and the worst link by name. It is persisted as `optical_budgets` in
the model (served by `inspect` and the session surfaces like the bandwidth and hop results) and is
recomputed from the model whenever the model is read.

`build` and `validate` take `--constraints strict|warn`. `strict` (the default) fails the build, and
makes a resolver candidate infeasible, when a link is over budget. `warn` records the same finding
as a warning (the build summary and `validate` print it, `validate --format json` carries it as
`optical_findings`) and the build succeeds; the mode is recorded in the model as
`optical_budgets.constraints`, and a model built under `warn` is re-elaborated under `warn`. The
option governs assessments of a finished model only: checks whose failure does not change what is
built. Today that is the optical budget and the latency bound; the hop bound, bandwidth and
oversubscription bounds and power budgets follow the same rule later and fail the build whatever
the mode until each is converted. A constraint that decides the model (placement, rack units, link
requests, port and device choices, wiring) and a malformed constraint always fail.

**Fiber type, grade and polarity.** Two more verdicts per path class, beside `state`:
`fiber` (`matched`, `mismatch`, `unknown`) and `polarity` (`correct`, `wrong`, `unknown`).

| Where | Field | Meaning |
|---|---|---|
| fiber `cable` | `fiber: {type: single_mode\|multimode, grade: os1\|os2\|om1..om5}` | the grade belongs to the type; multimode states it; refused on copper |
| fiber `cable` | `polarity: type_a\|type_b\|type_c` | manufactured type on the cable's connector of `N` positions: `p` to `p`, `N-1-p`, `p xor 1`; `type_c` refused on a 2-position cord and with breakouts, an assembly or a position map |
| `panel` | `fiber: {type, grade}` or `"none"` | fiber inside the part; `"none"` is an adapter (`mated_pairs` 1) holding none, distinct from absent (unknown) |
| `panel` | `face_adapter` | `{front, back}` of `key_up_key_down` (keeps `p`) or `key_up_key_up` (`N-1-p`) for `mated_pairs` 2; one value for `mated_pairs` 1 |
| `panel` | `fiber_map: straight\|crossed` | inside the part along its lane map, a lane's transmit position goes to the mapped lane's transmit (`straight`) or receive (`crossed`) position; none for an adapter |
| optical `modes` entry | `fiber_type` | the type the optic requires |
| optical `modes` entry | `reach` | a length, or `{by_grade: {om3: Q, om4: Q}}` (then `fiber_type` is required) |

A position is a zero-based fiber position of a connector face; the connector profile states, per
lane, the transmit and the receive position of the optic. The check composes the maps as positions
along the same route walk, never as a parity: a transmit position of one end must arrive on the
receive position of the other lane, and the receive position on the transmit position. A position
that leaves its lane (a reversing adapter or a type that moves lanes on a multi-lane face) is
`wrong` at the named step. A named type that sends a lane anywhere but where the cable's lane map
sends it is refused when the specification is bound to a design. Fiber: any stated component type
that differs from a stated end type, or two ends that differ, is a `mismatch` naming the component,
the step and both types; the reach of a link is the smaller, over the two ends, of the end's reach
for the worst (lowest) grade on the path. An unstated type, grade, adapter, map or `fiber_type`
makes that verdict `unknown` (never a pass, never a failure), and is listed in the class's
`unstated`; `state` stays the loss and reach verdict. A mismatch, an over-reach link or a wrong
polarity fails a `strict` build and is a warning under `--constraints warn`, in the same places as
the loss findings. A cable's stated type fills `polarity` on a connection that is exactly that one
cable and on its materialized cable, never for a cable inside a longer passive path.

<a id="latency-bound"></a>
### Latency bound (RT-ARCH-818)

`RT_MAX_LATENCY_PS` bounds the time between the two furthest terminals of a reachability domain:
any two terminals of the domain are within it along their lowest-latency path. It is admitted
exactly where `RT_MAX_HOP_COUNT` is (a cell or a network domain that has `RT_REACHABILITY_TERMINALS`,
inside `current_block` like any domain property), takes a positive integer number of **picoseconds**,
and several clauses accumulate to the smallest (at the root of a script; a second clause on one
domain inside a `current_block` is the same conflict the hop bound reports). It is the hop bound's
shortest-path fold with a weight per edge, over the same lowering of the fabric, so a design may
state both.

Vocabulary (formats stay v1; each field is optional; absent means unstated, and unstated is never
zero except where noted):

| Where | Field | Unit | Meaning |
|---|---|---|---|
| `cable` | `propagation_delay` | `picoseconds_per_meter` | delay of this cable stock; the signal travels the cable's own length, slack included, rounded **up** to the picosecond per cable |
| `modes` entry | `forwarding_latency` | `picoseconds` | time to cross the device from an ingress port of this mode to an egress port, port to port through everything inside it; cut-through and store-and-forward are different modes |
| optical `modes` entry | `optic_latency` | `picoseconds` | time the optic adds each time a frame enters or leaves it (forward error correction); absent adds nothing beyond the forwarding latency (state here only what the forwarding figure excludes); an explicit `unknown` is unstated |
| `panel` | `internal_latency` | `picoseconds` | fiber inside the passive part; `0` must be written |

Values are whole literals or an explicit `unknown`, never a parameter. Sources follow the optical
rule exactly: the component's `source` cites a URL and a retrieval date, or its title starts with
`Configured` (configured intent); the repository-wide test that scans for loss values scans for
these too.

Weights are kept in half-picoseconds so the two internal edges of a forwarding device carry exactly
half of its figure each. An edge of the lowered graph is one of: a strand of a physical link (the
whole link between two terminals: its cables' propagation delays, the `internal_latency` of each
passive part it crosses, and the `optic_latency` of the mode at each end); one of the two internal
edges of a forwarding device (half of the `forwarding_latency` of the mode of the port it touches,
so crossing between ports of different modes costs the mean of the two figures); or a link inside
a modelled device, which states no latency and is therefore an unstated figure.

Three states: **within the bound** (every figure in the part of the fabric the domain reaches is
stated and every pair is within), **over the bound** (the stated figures alone, with every unstated
figure counted as zero, put a pair over it: a lower bound over the bound is over the bound), and
**unknown** (not over, with an unstated figure on an edge the domain's terminals can reach; the
components are named by specification and mode, with how many parts lack it). Unknown is never
reported as passing and never an error by itself. Unreachable terminals are the hop bound's error.

The result, `latency_bounds` in the persisted model (served by `inspect`), has one entry per
bounded domain: the bound, the worst latency (exact, or a lower bound when not every figure is
stated), the two furthest terminals, the margin or the shortfall, and one row per path class (the
sequence of specifications along the lowest-latency path) with the number of terminal pairs in it,
its worst pair, and the contribution of each component along that path. Among equal latencies a
pair's path is the one a Dijkstra search from its first terminal settles first. It is recomputed
from the model whenever the model is read.

`--constraints strict|warn` governs it as it does the optical budget: `strict` (default) fails the
build when a domain is over its bound, `warn` records it (printed as a warning, `validate --format
json` carries `latency_findings`) and builds; the mode is recorded as `latency_bounds.constraints`.
A device with several internal stages (a chassis spine) states its latency in one of two ways: one
figure per mode for the device as a whole (its inside is not modelled; the figure is the port to
port time the source states, and says which crossing it is), or, if its stages are modelled as parts
with internal links, one figure per stage. The configured chassis of the lane-shuffle proof design
is one figure.

#### Equal latency whichever way a packet goes: path spread and pair spread

A fabric that load-balances over many equal-hop paths needs those paths to take the same time, or
packets of one flow arrive out of step. Two more properties, admitted exactly where
`RT_MAX_LATENCY_PS` is (a cell or a network domain with `RT_REACHABILITY_TERMINALS`, inside
`current_block`, several clauses accumulating to the smallest) and taking a **nonnegative** integer
number of picoseconds (**zero is a legitimate bound**: all such paths are equal):

- `RT_MAX_LATENCY_PATH_SPREAD_PS`: for each pair of terminals of the domain, over **every
  minimum-hop path** between them, the largest latency minus the smallest. A minimum-hop path is a
  path with the fewest edges of the same lowered graph the hop bound reads (a path may pass
  through a terminal; a physical link is one edge, a forwarding device two). The domain's path
  spread is the largest over its pairs; the finding names the pair, the slowest and the fastest
  path, and the components where they differ (for example the trunks to one spine hall), with
  which parts of each are on one path and not on the other. It is computed without listing paths:
  one breadth-first layering per terminal, with the smallest and the largest total latency per
  vertex over the edges that go one layer further, O(V + E) per terminal.
- `RT_MAX_LATENCY_PAIR_SPREAD_PS`: over the pairs whose fastest paths cross the same number of
  forwarding devices (so same-leaf pairs are not compared with cross-leaf pairs), the largest
  fastest-path latency minus the smallest. The domain's pair spread is the largest over those
  groups; every group is in the result. It rides on the searches the bound already runs.

A domain with any of the three properties is assessed; a spread is reported whenever it is, with
`max_ps` and `margin_ps` only when a bound is authored. States as for the bound, with **no**
over-the-bound shortcut for an unknown figure (a difference of two lower bounds is not a lower
bound): **within**, **over**, and **unknown** when an unstated figure lies on a path the spread
reads (the path spread reads only edges on minimum-hop paths between two terminals of the domain,
so a missing figure on a part such paths never use leaves it exact; the pair spread is unknown
whenever the bound's result is not exact). Unknown is never a pass and never an error by itself.
`strict` (default) fails the build naming the spread clause and the `--constraints warn` hint;
`warn` records it (printed with the latency findings, `validate --format json` carries it in
`latency_findings`).

<a id="latency-spread-size-guard"></a>
**Path-spread size guard.** The normalized latency fold multiplies the number of ordered
terminal-group pairs by the number of tight edge classes (at least one). Its budget is
200,000,000,000. The independent graph check uses a budget of 5,000,000,000 for search
anchors times graph edges. An anchor can serve several terminals on the same chain.
When the applicable estimate exceeds its budget, the path-spread result is `not_assessed`
with a reason. An authored bound makes that result a build error under `strict` and a
warning under `warn`.

<a id="specification-format"></a>
### Specification format: power and serial protocols

Specification files declare `"format": "computwin.specifications.v1"`. The reader accepts that
one format only: any other value is rejected whole with `unsupported specification format: found
<found>, accepted computwin.specifications.v1`. There is no migration; read the vocabulary below.

- **Serial protocols (RT-ARCH-744).** `jtag`, `uart`, `spi`, `i2c`, `i2s` and `sd` join `usb`,
  `electrical` and the rest as protocols. They are ordinary protocols on ordinary terminals: a
  JTAG header, a UART link and an I2C bus are modes, terminals and links like any other, and a
  recovery or debug path is a set of terminals with those protocols. Mode compatibility between
  two ends is equality of the protocol, rate, lanes and generation, as before.
- **Power (RT-ARCH-387).** Protocol `power` marks a power terminal. Its direction is the Verilog
  port direction of the interface that carries it: an `output` is a source (power-out), an
  `input` is a load (power-in); there is no direction field. A `power` mode states the voltage
  range it delivers or accepts as flat integers, `voltage_min_mv` and `voltage_max_mv` (both
  required, positive, min not above max), and optionally `current_limit_ma` (positive). The three
  fields belong to the `power` protocol; on any other mode they are an error. Each error names
  the specification, the mode and the field.
- **Conductors.** There is no `power` medium. A power cord is a `copper` cable; a bus bar, plane
  or board trace is an `internal_link`. Its mode is `power` with the voltage range it is rated
  for, and its rating in current is the fact `current_rating` (unit `milliamps`, positive)
  beside `length`. The fact belongs to a cable, assembly or internal link.
- **Compatibility** (`P2:PowerLinkCompatibility`, a `validate` check row). A link or cable that
  carries power must join an `output` to an `input` (two outputs, two inputs and an `inout` end are
  refused, naming the ends); the source's range must lie within the range the load accepts, at the
  terminal and at every wrapper that exports it; and within the range the conductor is rated for.
  The failure names the link, both terminals and both ranges: `power link B/core_supply: source
  B/buck/vout delivers 1045-1155 mV but load B/pkg/die/vdd accepts only 855-945 mV`. A wrapper's
  power mode must agree with the terminal it exports in the direction power flows (an input wrapper
  accepts no more than the exported input, an output wrapper states a range that contains what the
  exported output delivers). The export is a link like a cord, so its failure is the same rule with
  the same message: `power link <wrapper terminal>: source ... delivers ... but load ... accepts
  only ...`. `current_limit_ma` and `current_rating` are not compared by this rule: what a source
  can deliver is a limit for the load downstream of it, which is the next rule.
- **Downstream budget** (`P1:DownstreamPowerBudget`, a `validate` check row). The load behind a
  power terminal or conductor fits its current limit.
  A part draws its `power` fact when it states one (milliwatts; a fact of 0 on a part that is a
  load is refused, since it would pass every budget in silence); a part that states none draws
  what its own `output` terminals supply, so a UPS, a PDU or a regulator carries what is behind
  it. The current at a terminal is that power over the low bound of its mode's voltage range (a
  constant-power load draws most there), in whole milliamps rounded up, and it is compared with the mode's `current_limit_ma`; a
  conductor is compared with its `current_rating`. A wrapper's terminal is checked like the
  terminal it exports. A terminal or conductor that states no limit is not checked, and a design
  with no power connections has nothing to check: `RT_POWER_MEMBERS` and
  `RT_MAX_POWER_MILLIWATTS` stay the authored form for it. The failure is one message at every
  scale, naming the terminal or conductor and what was measured: `downstream power budget at
  B/pdu/feed: the load behind it, 420000 mW, draws 1827 mA at 230000 mV, over its 300 mA
  limit`. A failed row fails `validate` and `build`, whatever the scale: the same code decides a PDU
  outlet and a die's supply pin.
- **Required power terminals** (`P3:PowerLoadSourced`). A power terminal whose interface is
  `required` has a cord, bus bar or rail wired to it. A removed cord or rail is reported at the
  load that lost its source: `power load B/pkg/die/vdd has no source: its interface is required and
  no cord, bus bar or rail is wired to it`. Where the design states a reachability domain over the
  power terminals, that domain names the cut-off load first (the constraint stage runs before the
  checks).
- **Connector mating** (`MK7:ConnectorMating`, a `validate` check row, any protocol). A conductor
  end mates the face it meets: the same connector spelling, or spellings the design's catalog lists
  as mates whose contacts agree. One rule at a cable end on a device face, a cable end on a panel
  or part, and an internal link or board trace end on a terminal. The message names the face and
  both connectors, and the contact where the catalog lists them as mates that disagree.
- A part that passes power says so with `forwarding: all_ports`, as a connector cage does, and a
  reachability domain over power terminals (the feed's output and the loads' inputs) makes
  `simulate --fail-vertex` on a device list the loads that lost their source.
- The model carries the three mode fields wherever it carries a mode (the bound mode of a
  captured specification, and a terminal's interface mode in an internal topology) and the rating
  wherever it carries a fact. The checks above read the persisted `power_network` of the FabricDef:
  every part with a power terminal and every power conductor, with each terminal's direction, its
  power modes, the terminal it exports and, for a conductor, the terminal it is wired to, and
  each part's `power` fact and each conductor's `current_rating`. A conductor end whose connector
  differs from the face it meets is persisted as an `end_faces` row. Both are absent from a
  design with no power terminal and no such end.

The specification reader rejects every cable and harness medium except
`fiber` and `copper`. A `backplane` or `electrical` medium fails when the
specification file is read, with the manifest entry, line and component
named, so it never reaches lowering. Model backplane interconnect as authored
copper assemblies with a length model (RT-ARCH-740).

Native lowering still rejects:

- cable harnesses without an authored strand map;
- a harness common face on a panel lane-group face without its binary
  remainder ("dangling passive cable path"). With the panel back patched, the
  common face hands over at the panel and composes (RT-ARCH-357/358;
  `crates/fabric-engine/tests/verilog_cable_assemblies.rs::grouped_panel_common_face_*`);
- a composed leg through more than one cable assembly hand-over;
- device breakouts whose ports are lane groups;
- pin and bus interfaces on cables, panels and network devices.

Schema validity alone does not establish lowering support. An explicit
shared-bus internal-link component remains distinct from interpreting an HDL
vector as a physical bus.

Device substitution uses wrapper modules or an explicit integer profile
parameter with conditional generate. Standard Verilog has no module-type
parameter: do not implement one by inventing syntax. Changing a topology count
is independent of choosing a different device specification. Immutable device
facts cannot be overridden by physical constraints or preference scores.

<a id="connections"></a>
## 4. Netlist connectivity and physical realization

Adopt the familiar object model: module definitions, cell instances, ports,
pins and nets. A pin is a port on an instance; a top-level port is exposed by
the selected design. A net records connectivity. A physical cable or assembly
is a separate instance with its own identity, properties and failure boundary.
The same logical/physical separation appears in FPGA
[logical-port to physical-pin binding](https://docs.amd.com/r/2025.1-English/ug912-vivado-properties/PACKAGE_PIN).

Use these rules consistently across native lowering and the former prototypes:

1. Aliases and hierarchy feedthroughs preserve the same attachment. They do not
   create another physical endpoint or cable. Normalize aliases before counting
   occupancy; two aliases of one terminal are not two terminals.
2. An explicit cable/link instance has separately connected terminals. It owns
   its link kind and typed facts, and must bind compatible endpoint interfaces.
3. A net joining multiple device interfaces declares a logical connection.
   It becomes physical connectivity only under an explicit realization contract:
   an authored link/assembly, a typed internal bus/backplane specification, or
   an engine link request with an allowed medium/mode/stock/route policy. Missing
   realization semantics is an error, never an invented cable. This extends the
   initial inventory prototype, which rejects all bare device-port joins.
4. Multi-drop buses declare fanout and role semantics. They do not lower to a
   guessed set of independently replaceable binary cables. Breakout and harness
   instances preserve exact terminal groups and shared assembly identity.
5. NUMA membership, containment and switch forwarding are typed relationships,
   not electrical nets or physical cables. Unused optional ports may remain
   unconnected; required connections and duplicate physical occupancy are checked.

These rules hold across module boundaries. Generated instances, explicit named
port maps, constant slice aliases and exported wrapper terminals all resolve to
one typed endpoint identity such as `r/hosts[0]/server/nic0`; a wrapper's exported
terminal must agree with the HDL wiring of the child it names and may only name a
component inside its owner. A dangling required end, duplicate occupancy (directly
or through an alias), an incompatible mode set, a wrong-width binding or a
cross-owned export rejects by instance and terminal name. The executable example
is the [connectivity-identities fixture](../../tests/fixtures/verilog/connectivity-identities/design.v)
with `crates/fabric-engine/tests/verilog_connectivity_identities.rs` (RT-ARCH-122).

A cable end on a terminal that a computer or switch exports from an inner chip
mates that device's face, whether the cable is two-ended or an assembly: its
kind, connector and lane group are checked on the exporting computer's or
switch's terminal, and the bound face port names that device (RT-ARCH-766). The
connector is the device terminal's when it declares one, otherwise the chip
terminal's: either terminal may omit the connector the other declares, and when
both declare one they must agree (the error names both terminals and
connectors). Lane groups belong to computers, switches, panels, two-ended
cables and harnesses; a lane face on a rack or a chip is rejected and points to
the exporting computer or switch. An end on a chip terminal that no computer or switch exports is
still rejected as not a device or panel face: a terminal that is not exported to the face where
the cable mates is an error at every scale, because the cable would bypass the device it enters.
What a computer or switch may export a terminal to is not limited to NICs and ASICs. Any component
that owns a terminal can sit behind a device port (a storage device, a board connector or the
generic `component` kind), and the cable still ends at the device's face.

A harness face that spans several devices of one carrier (a trunk header on a tray carrier that
routes lanes 0 to 3 to one board and 4 to 7 to another) is the carrier's face. The carrier, a
`board` or any part that is no computer or switch, declares the lane group and `export`s each lane
to a port of the device it reaches, as any wrapper exports a terminal. The harness's common face
mates that lane group lane for lane; the assembly stays one assembly, binds its common face at the
first lane's port, and each leg ends on a device port. A face mated directly across the lane faces
of two devices, with no carrier face, is still rejected.

A multi-chip switch (a tray whose two boards share one switch face, an NVLink switch tray) is one
`switch` specification whose terminals `export` to `network_asic` children, with an `internal_link`
that the switch owns between the chips. It is one device: one BOM row, one rack position, and the
internal link is no cable in the cable schedule. The power fact is the switch's own; the chips'
facts are not added to the budget. In the graph the switch is one crossbar unless its chips
forward on their own, which today only NVLink chips do. A lane group and a partition for a face
that spans the chips are declared on the switch, with each lane exported to the chip that has it,
and a cable or harness mates the switch's face: its connector, lane group and partition are read
from the switch specification, not from the chips. The part to model when the internal link must be
failable, or the chips are separate devices on one carrier, is the carrier face above, with the
devices as separate switches.

A cable ends at a terminal of any part, with no list of part kinds (RT-ARCH-741, RT-ARCH-799): a
cord on a utility feed, a UPS or a PDU, a fiber on a storage device, a cable on a `component`. The
end is owned by the nearest container that carries the part, as a link is, and the graph gives it a
`terminal` vertex owned by the part's node, at `{part}/{terminal}`. The same holds for a terminal of
a computer or switch that is no logical port (a power inlet, a USB port): the end is that device
terminal, listed in the topology of the container that carries the device, and the child terminal
that the device exports is bound to the same vertex. The checks of a cable (connector mating, mode
compatibility, and for power the direction and the voltage ranges) are the same at every end. A part
that wraps another and exports its terminal ends nothing: the cable ends at the part that has the
terminal. A terminal inside a computer or switch that the device does not export is no face, and a
cable cannot end there.

The `component` kind is for a part that is neither compute nor network, such as a regulator, a
capacitor, a bridge chip or a card. It is ordinary internal inventory: it may own terminals and
interfaces and sits wherever its `allowed_parents` permit, from a datacenter down to a board. It
carries no semantics beyond that.

Internal inventory and the links between it belong to the nearest enclosing node of the physical
hierarchy (a computer, switch, rack, panel or facility scope), not only to a computer or switch. A
board directly in a rack therefore owns a trace between two parts it carries, and the rack's
internal topology records the board as their physical parent. A link end is either a part that
this owner owns, or the face of a computer or switch that this owner carries directly (a trace
between two switches on one board); the device becomes a member of the owner's topology. An end
that belongs to another owner is rejected as crossing physical ownership. A design that has no
node of the physical hierarchy above a package or a board still has no owner for it.

Illustrative library declarations below are ordinary structural Verilog. Their
physical specifications are supplied separately; syntax acceptance alone does
not validate the device or cable facts.

<!-- rt-example: library-declarations -->
```verilog
(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.switch.v1" *)
module ethernet_switch(inout wire downlink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber_cable(inout wire a, b); endmodule

module design;
    wire host_end, switch_end;
    server host(.uplink(host_end));
    ethernet_switch leaf(.downlink(switch_end));
    fiber_cable cable(.a(host_end), .b(switch_end));
endmodule
```

Passive panels use `kind: "panel"` and a typed `panel` contract. The ordered
`front` and `back` lists name every physical terminal exactly once. Each terminal
also appears in the ordinary interface bindings and declares its supported
modes and connector. For example:

<!-- rt-example: panel -->
```json
"panel": {
  "front": ["f0", "f1", "f2"],
  "back": ["b0", "b1", "b2"],
  "wiring": {"type": "shuffle", "mapping": [1, 2, 0]},
  "strand_continuity": "identity"
}
```

`wiring` also accepts `"straight_through"` and `"reverse"`. These mappings are
complete bijections between equal-capacity, uniform connectors; each strand
keeps its connector-local index. Native fanout and arbitrary strand permutations
remain unsupported.

A lane-grouped `straight_through` panel may mix connector profiles across lane
faces, but never within one face; an ungrouped panel stays uniform. When its faces
differ, lowering derives an ordered schedule (`computwin.panel-schedule/v1`) from
the authored ordered faces and the catalog: each front face fans out to whole
following back faces, with no other internal permutation. A face may change
profile (a 1:1 LcDuplex-to-Sn segment, or an Mpo8 face to four Sn faces) when
its catalog active pairs are conserved; that conservation is the only profile
rule. Split or merged faces, unconserved profile changes and non-straight wiring
reject. Uniform panels keep the scalar breakout encoding; a uniform schedule
rejects. The executable example is
`heterogeneous_lane_panel_lowers_to_exact_ordered_schedule` in
`crates/fabric-engine/tests/verilog_panels.rs` (RT-ARCH-107).

A lane-grouped panel may also use a different connector on each side when its
faces carry the same lanes (LC-to-SN or MPO-12-to-MPO-8 conversion cassettes).
Lowering records the front and back connector types (`front_connector`,
`back_connector`), lanes cross by active-pair ordinal, and each side's cables
are checked against that side's type (RT-ARCH-766).

Panel connectors are exact keys of the design's catalog, resolved when the panel is
inventoried, before any cable: an alias is rejected with the key to write and a
spelling the catalog does not define is rejected as unknown. A panel's connectors may be
electrical as well as optical, whether the built-in cages (`Qsfp`, `Osfp`, `QsfpDd`, `Sfp`) or
electrical entries the design authors (RT-ARCH-799); the optical and electrical rules are the same.

A panel is the pass-through part at every scale: a patch panel, a bulkhead, a connector pair, an AC
coupling capacitor. A panel that an internal link ends on joins the topology of the container that
carries it, as a part with terminals, and wires each front terminal to the back terminal its wiring
map names, in the graph, as a package wires a ball to a die pad. A path along a board trace
therefore crosses the panel in `trace`. A panel carries one protocol from a front terminal to the
back terminal it is wired to, and a panel that does not is an error naming both terminals.

Every patch and trunk is a separate HDL cable instance.
The system model preserves those cable identities and panel terminal paths,
and records the complete segment membership of each device-to-device path.
The engine intersects supported physical mode tuples across the complete path,
honors every segment's hard requirements, and ranks the remaining common choices
using the declared objectives. Mode IDs remain local to each cable specification;
a shared rate alone does not establish protocol/lane/generation compatibility.
Conflicting hard requirements reject with their source locations. Unused optional
panel positions do not manufacture connectors;
populated dangling paths, branches and closed passive loops reject.

The default `panel.signal_model: "qualified"` retains exact mode tuple matching.
An explicitly passive continuity model may select `"transparent"`: each cable
mode must match the protocol and every supplied rate/lane/generation field in
one complete panel alternative. Missing panel fields stay unknown in the output;
they are not inferred from the selected cable. This declares signal continuity,
not verified physical reach or an electronic panel rating. Known contradictions
still reject; active device and cable capabilities retain exact matching. All
segments still share one complete configured tuple, and aggregate bandwidth
counts that configured device-to-device route once.

Panels require an explicit containing rack. Materialized panel height must be
authored and positive; width, depth and placement are never synthesized by native
panel lowering. Source-ordered terminal lists are identified as
`port_indexing: "ordered"` in the materialized model, distinct from sparse
panel-face connector IDs. The executable example is the
[passive-panel fixture](../../tests/fixtures/verilog/panels/design.v).

Configured service resources belong to an explicit `computer`, `switch` or
`datacenter` specification. Each `service_resources` entry has an owner-local
`id` and a `capacity` quantity in `bytes_per_second`; its value is a positive
integer literal, an exact HDL parameter reference, or an explicit unknown.
Component PCIe generation/lane labels never supply this service capacity.

A `service_link` kind is a nonhardware relation primitive with two ordinary HDL
terminals. It creates no device, connector or purchased cable and cannot assert
physical occupancy, terminal modes or hardware inventory facts. Its relation
specifies exact `from_terminal`/`to_terminal`, direction, resource references and
optional logical stage `id`. Device scope requires a medium and endpoints under
the same typed computer/switch owner. Fabric-transit scope joins distinct ports
of one switch inside its typed datacenter resource owner and has no medium field.
Resource references must resolve in that exact owner; name resemblance does not
establish ownership. Fabric resource IDs must also be globally unambiguous in
the current native fabric-service carrier; ambiguous declarations reject.
Reuse across separate stages remains separate incidence;
a duplicate reference within one stage rejects.

`fabric_service_resources` on a direct physical cable assigns its exact route
the declared datacenter resources. Passive multisegment annotations are currently
unsupported and reject rather than guessing how often a resource is consumed.
The complete configured examples are
[c-layout-machine](../../examples/designs/c-layout-machine/design.v) and
[hdd-stream](../../examples/designs/hdd-stream/design.v). Persisted service admission recomputes this projection from
captured typed owners, endpoints, specifications and parameter bindings. This is
producer consistency, not independent checked HDL refinement or measured
throughput; clients retain unknown capacities and exact per-stage multiplicity.

<a id="constraints"></a>
## 5. Constraint objects, syntax and precedence

Use a real Tcl interpreter with a restricted command environment and
EDA-style object collections: `get_cells`, `get_ports`, `get_pins`, `get_nets`,
`get_property` and `set_property`. This borrows conventional
[object queries](https://docs.amd.com/r/2021.2-English/ug835-vivado-tcl-commands/get_pins),
not full XDC/SDC compatibility or FPGA timing semantics. `get_ports` addresses
only top-level ports; hierarchical instance interfaces use `get_pins`.

Select by exact canonical path by default. Explicit `-glob` or `-regexp` opts
into pattern matching; neither is implicit. Braced Tcl arguments preserve
literal generated indices. These exact-selection defaults and cardinality
checks are deliberate CompuTwin extensions. Queries return typed collections.
A required assignment must resolve at least one target; a singleton property
must resolve exactly one. Unknown properties, wrong object kinds, missing
required targets and unsupported constraints fail with file/line diagnostics.

**The command surface.** A constraint file is Tcl run in a safe interpreter that hides every
command but the ones below; any other command, including `proc`, `exec`, `source`, `open` and
SDC commands such as `set_false_path`, fails with `invalid command name "<command>"` and the
file and line. The subset has **no `proc`**: a procedure cannot be defined, so repetition is a
`for` or `foreach` loop or a `current_block` body (see below), and a helper is written inline.

- Tcl language and data commands: `set unset append lappend incr list lassign lindex llength
  lrange lreplace linsert lset lsearch lsort lreverse concat join split dict array`, the control
  commands `if switch for foreach while break continue return error catch`, `expr`, `string`,
  `regexp`, `regsub`, `format`, `scan`, `binary`, `subst`, `eval`, `apply`, and the scope commands
  `global variable upvar uplevel`.
- Object queries: `get_cells get_ports get_pins get_nets get_domains get_planes get_contracts
  get_wiring_rules get_cables get_lanes get_crossbars`.
- Properties: `get_property` and `set_property`.
- Declarations: `create_network_domain`, `create_plane`, `create_contract`,
  `create_wiring_rule`.
- Scoping: `current_block`.

The list is the one in `crates/fabric-verilog/src/constraints.tcl` (the `permitted` list and the
`interp alias` lines).

<!-- rt-example: tcl-selection -->
```tcl
set_property RT_RACK_U 3 [get_cells {rack/servers[1]/host}]
set_property RT_PHYSICAL_PORT {nic0} [get_pins {rack/servers[1]/host/uplink}]
set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets {rack/uplink}]
```

`RT_RACK_U` and the system model's `RackPlacement.start_u` use a one-based,
bottom-up rack coordinate: U1 is the bottom unit. A device occupies the inclusive
interval `start_u` through `start_u + height_u - 1`; its specification supplies
`height_u`. The interval must fit the declared rack and must not overlap another
device. This placement supplies no world position or connector geometry.

`RT_ALLOWED_RACK_U {1 3 5}` names the hard set of permitted start units for a
rack-equipment cell (Computer, Switch, Panel or RackEquipment), using the same
bottom-up coordinate. Values are positive canonical decimal integers. It is one
exact unordered set: a repeated clause naming the same set, in any order, is
idempotent and the obligation records the set in ascending numeric order; a clause naming a
different set is a conflict. An `RT_RACK_U` on the same target pins it, and a pin outside the set
is a hard conflict. `RT_PREFERRED_RACK_U` orders permitted start units. It may
not name a value outside the set, and it is invalid on a target without
`RT_ALLOWED_RACK_U`. See section 6 for resolution.

When translating an elevation numbered from the top, convert the topmost
source slot using `start_u = rack_units + 2 - source_u - height_u`.
For example, a 2U device starting at top-down U17 in a 42U rack occupies native
U25–U26. A source already numbered from the bottom keeps its `source_u`.
The authoring constraint always uses the native bottom-up value; the engine does
not infer the source convention from instance names.

**Module trays.** Shuffle parts, breakout cassettes and similar modules are
manufactured configurations that sit side by side in a rack-mounted tray; a tray
may also be several rack units high, and a patch panel that mounts directly in
a rack keeps its own `rack_units` and may be several units high. A designer
authors a tray as an ordinary specification of kind `tray` that states two
facts, and instantiates it wherever it is needed, so one SKU repeats across the
datacenter:

```text
{"id": "acme.shuffle_tray_1u4.v1", "revision": "1", "kind": "tray",
 "source": {"title": "Configured shuffle tray: 1U, 4 module positions", "reference": "...", "revision": "1"},
 "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"},
           "module_positions": {"value": {"literal": 4}, "unit": "count"}}}
```

A tray that states `module_positions` is a module tray; one that states
neither fact is plain containment, as before. A tray declares no terminals
(like a rack, a facility scope and a hall it is a transparent container: its
ports pass nets through). The module is a part of kind `panel` in a cell below
the tray, before any rack; the tray's module is recognized by that containment,
with no property of its own. Its position is its 0-based ordinal among the
tray's modules in instance order. Three rules, each an error naming the part and
the tray: a module must not state `rack_units`; a tray holds at most
`module_positions` modules; a panel in no module tray with no positive
`rack_units` fails at materialization with both remedies named. The tray is
rack inventory: `RT_RACK_U` places it, with the capacity and overlap checks of
any rack-mounted unit, and `RT_RACK_U` on a module is an error. In the
materialized model the tray is a `rack_equipment` row with role `module_tray`
(its hierarchy node stays a `tray`) and a `module_positions` count; a panel
states exactly one of `height_u` and `tray: {tray_id, position}`. A tray is one
instance path for `simulate --fail-scope`, and so is each module in it.

A Computer or Switch specification may declare `port_capacity_partitions` for
fixed configured parent/slice rate accounting. Each parent has an explicit ID,
form factor and integer `capacity_bps`; its distinct terminal slices have positive
allocations summing exactly to that capacity. Every configured mode of a slice
must have a known rate within its allocation. A parent is not another link
terminal, and its capacity is not a selectable mode. Source-local terminal IDs
project to exact native terminal paths, retaining parent grouping and declaration
order in hardware facts. `lane_mapping_unknown` records why conductor mapping is
unavailable; capacity alone supplies no electrical lanes, optical polarity or
continuity. These fixed partitions do not enable the separate unsupported
lane-group/breakout assembly semantics. A partition with no installed optic whose
faces are lane groups of several lanes (a bare cage, such as a copper header)
carries `faces` in its hardware facts: the lane count of each face in slice order,
lowered from the device's lane groups and never authored (a specification that
writes it is refused). The slices of a face are its lanes, lane `l` being the
connector's active pair `l`; the route check reads the lanes of a cable end plugged
into the face from it (RT-ARCH-1004). A link-granular partition, a partition with an
installed optic and a face of one lane record no `faces`, and the field is not
stored when empty. Persisted producer metadata revalidates
ownership, arithmetic, declared/bound/configured rates and projection equality;
materialized trust compares the complete hardware facts with their native source.

`RT_POSITION_MM {x y z}` assigns an explicit position to one specified Rack
cell (on any other cell it is only the frame of the positions authored below it, see
[`current_block`](#module-scoped-constraints-current_block)). The three signed decimal integers are millimeters in the design's global
coordinate frame; outside a `current_block` they are not relative offsets from the containing HDL
module (inside one they are offsets from the block, see below).
The engine retains the exact tuple, typed hierarchy identity and source clauses,
and projects meters into the native rack inventory. Values are bounded to
±4503599627370495 mm to preserve distinct millimeter coordinates in that projection.
Unassigned racks and connector positions remain unknown. This property supplies
no rack dimensions, clearances, cable routing distances or inferred placements.
A Rack specification's own `width`, `depth` and `height` millimeter facts are
recorded as the rack's native `envelope_mm` and revalidated on reopen
(RT-ARCH-754). A missing or unknown dimension, or one covered by an authored
stand-in, gives no envelope. The position is a point inside the rack's closed
envelope, and the devices and panels of a Rack lie inside it; no orientation or
reference corner is implied.
Conflicting assignments reject; persisted meter positions are revalidated against
the exact source tuple.

`RT_ROW [get_cells row_scope] [get_cells rack]` assigns one specified Rack to
one actual ordinary HDL ancestor scope. Row membership is explicit, independent
of coordinates, and never inferred from a display path. A physical device cannot
stand in for the row scope; nonancestor, ambiguous and conflicting assignments
reject. Unassigned racks retain unknown row membership. Native artifacts capture
typed declaration paths and revalidate ancestry and exact row projection without
source files. Materialized trust compares row identities to that native model;
standalone materialized identity validation is not an independent ancestry proof.

`RT_SIBLING_ORDER 0 [get_cells {rack/servers[1]/host}]` pins one modeled
hierarchy node to a zero-based position among its exact physical siblings.
Roots form their own sibling group; ordinary HDL wrappers do not create physical
parents. Pins must fit the group's population and cannot reserve the same slot
for different siblings. A cable or unmodeled scope is not an eligible target.

Unpinned positions are explicit resolution choices. The producer fills free slots
by typed identity order for deterministic output; this selection policy is not
an authored order, physical placement, or a relationship inferred from a name.
Persisted native hierarchy context distinguishes an authored obligation from a
selected position. Admission accepts any dense unpinned assignment consistent
with the same pins, then checks traversal against canonical parent/sibling
preorder. Changing only sibling order or only traversal order rejects; storage
or declaration permutations do not change the contract. This remains diagnostic
native evidence, not checked source authority.

A path passes through a part only if the part forwards. A switch does (its crossbar),
an internal link or bus does (it joins its terminals), and any other part says so with
the one specification field `forwarding: "all_ports"`: a connector cage, a PCIe switch, a
USB hub or a bridge chip that joins the terminals a link ends on. The graph then gives it
one hub, joined to each of those terminals as a switch's crossbar is, and `trace`,
reachability and failure analysis pass through it. A part that does not say so does not
forward, so a CPU package, a die, a NIC and a computer are endpoints for signals. The field
is refused on a computer, a switch (apart from the NVLink switch below), a link, a NIC, a
transceiver and a connector. An NVLink chip keeps the crossbar of the NVLink projection and
gets no second hub.

An explicitly declared NVLink switch may use `forwarding: "all_ports"` on its
own unexported boundary terminals when physical ASIC population is unknown.
Output retains device-level logical forwarding and exact supported modes; it
creates no chip inventory. Device forwarding and exported chip ownership cannot
claim the same terminals. Known ASIC topologies continue to use exact child-chip
exports. The native hierarchy's NVSwitch role describes the authored owner at
its declared granularity and does not imply an ASIC count.

Logical NVLink relations may retain a positive authored cable-length intention
as `physical_intent.cable_length_mm` while `physical_realization` remains unknown.
This is configured intent, not measured length, electrical lane count, physical
cable inventory or a graph routing-distance fact. Captured specification quantities
bind its units and value; missing length stays absent.

`RT_REQUIRE_RATE_BPS` requires the exact configured line rate, not minimum
bandwidth. `RT_REQUIRE_MODE` selects an exact cable-specification mode ID
supported by both actual cable terminals. `RT_MAX_LENGTH_MM` is an inclusive
upper bound on actual cable length. Multiple maximum-length clauses accumulate:
the effective bound is their minimum, and each distinct clause retains its source
in output evidence and diagnostics.

`RT_MIN_RATE_BPS` requires a positive inclusive minimum configured line rate on
each realized physical cable selected by its net collection. It uses exact
unsigned 64-bit bit/s arithmetic; multiple clauses accumulate by maximum and
retain each source occurrence. The floor filters feasible modes before preference
ranking and must also satisfy any exact `RT_REQUIRE_RATE_BPS` clause. A missing
required rate is incomplete input, not proven infeasibility. Passive segments
must still share a compatible complete physical tuple. The floor is per cable,
not a sum across cables, an aggregate oversubscription bound or a workload
throughput estimate.

Native producer metadata captures the exact constrained-net cable memberships
and selected configurations. Source-free admission checks membership coverage,
cable identities, selected mode/rate/length against captured specifications and
each hard net clause. This is consistency of captured producer context; it does
not independently reconstruct HDL aliases or grant checked source refinement.

Aggregate configured bandwidth uses explicit scalar pin sets within one typed
cell boundary (an ordinary HDL module may serve as the boundary):

<!-- rt-example: tcl-bandwidth -->
```tcl
set_property RT_BANDWIDTH_DOWNLINKS [get_pins -glob {leaf/down*}] [get_cells leaf]
set_property RT_BANDWIDTH_UPLINKS [get_pins -glob {leaf/up*}] [get_cells leaf]
set_property RT_MAX_OVERSUBSCRIPTION {3 2} [get_cells leaf]
```

All three companion properties are required. Downlinks name offered capacity;
uplinks name available capacity. Membership is authored, not inferred from port
direction or names. The positive numerator/denominator is reduced canonically;
multiple bounds all remain enforceable. Checked exact integer arithmetic requires
`sum(downlink bit/s) * denominator <= sum(uplink bit/s) * numerator`; overflow
fails closed. Eight100G links and four200G links satisfy a1:1 bound.

This bounded interface accepts scalar/indexed terminal bindings on
Computer/Switch specifications, either fixed or a selectable port-pool slot.
Every endpoint mode of every member of one group must use the same protocol
(Ethernet, InfiniBand or another), and every member route carries it; a group
mixing protocols is rejected.
A pool pin names the terminal chosen by the current port candidate, so the bound
is checked once per port candidate. Each member must select exactly one completed
physical route.
A whole-vector pin (for example `[get_pins leaf/down]` on a multi-terminal
interface) is an authored member set too: it denotes every scalar member of that
interface and is captured as exactly those `leaf/down[i]` members, one per
declared position. Persisted evidence that drops, repeats or renames a member is
rejected. The vector and one of its own members in the same or opposite set are
a duplicate or an overlap. Membership is still never inferred from direction,
names or hierarchy beyond the authored pins.

Contract addition (RT-ARCH-124, 2026-10-19): a set may also be authored as cell
instances, with `RT_BANDWIDTH_DOWNLINK_CELLS` and `RT_BANDWIDTH_UPLINK_CELLS`
(cell targets, typed cell collections, one clause per side). A member cell
denotes exactly the ports it declares in the elaborated netlist. This is a
structural fact read from authored source; ports are never synthesized from
names.

- A black-box Computer/Switch member denotes each of its declared ports. These
  are its specification interfaces, because binding requires the two to match.
- An ordinary HDL hierarchy member denotes, for each bit of each declared port,
  the one Computer/Switch pin inside the cell that the bit reaches through the
  netlist.

The following are input errors, never infeasibility:

- a cell that declares no ports, whether a black box or a hierarchy with no
  port list;
- a declared port bit that reaches no device pin inside the cell, or more than
  one;
- any other component kind;
- a cell outside the boundary.

If a side is authored both as pins and as cells, both must denote the same set.
Captured evidence records each member cell's declared ports, the pins they
denote and the cell's source location, under the explicit version
`computwin.aggregate-membership.v1`. Pin-only evidence keeps its original
unversioned form.

Source-free reload checks the following:

- a device member's ports equal its specification interfaces;
- a hierarchy member names one distinct captured device pin inside the cell for
  each declared port bit;
- the source location names a captured input document.

The hierarchy port list itself remains captured producer context.
A passive panel path counts once, with every segment sharing its complete mode
tuple. Duplicate aliases, opposite ends of the same route, overlapping sets,
unconnected endpoints and out-of-boundary membership are invalid. Different
boundary groups may share routes, but all groups use one joint mode assignment.
Hard aggregate bounds precede existing ordered mode preferences. Unknown rate
alternatives remain incomplete facts, never exhaustive infeasibility; existing
candidate/time bounds apply jointly with parameter enumeration.

Source-free admission rechecks captured typed membership, endpoint mode support,
segment continuity and selected exact rates. Captured pin/HDL context remains
producer evidence, not independent source refinement. This is configured line
capacity accounting, not inferred optical lane capacity, workload throughput or
a general graph nonblocking proof.

`RT_ALLOWED_CABLE_STOCK` is an unordered hard set of cable specification IDs.
Multiple clauses intersect; an empty intersection is infeasible. Each distinct
normalized clause retains its source, while equivalent assignments are
idempotent. Every realized cable on the selected net must use stock in every
authored allowed set. Stock preferences rank feasible choices and cannot enlarge
the allowed set.

A logical connection request is a `link_request` cell (RT-ARCH-122; contract
addition 2026-10-19). Its specification is nonhardware: exactly two link
interfaces, each bound to one fixed terminal, and no cable, part, mode,
connector, lane, transceiver or physical fact. It names which two endpoints
must be joined, never how.

<!-- rt-example: link-request-specification -->
```json
{
  "id": "example.link.v1",
  "revision": "1",
  "kind": "link_request",
  "source": {"title": "Logical connection request", "reference": "example", "revision": "1"},
  "interfaces": {
    "a": {"direction": "inout", "granularity": "link",
          "binding": {"kind": "fixed", "terminals": ["a"]}, "required": true},
    "b": {"direction": "inout", "granularity": "link",
          "binding": {"kind": "fixed", "terminals": ["b"]}, "required": true}
  },
  "terminals": [{"id": "a", "modes": []}, {"id": "b", "modes": []}],
  "modes": []
}
```

The request is instantiated like any other cell between two nets:

<!-- rt-example: link-request-library -->
```verilog
(* blackbox, rt_spec = "example.host.v1" *)
module host(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *)
module link_request(inout wire a, b); endmodule
module design;
    wire left_end, right_end;
    host left(.uplink(left_end));
    host right(.uplink(right_end));
    link_request link(.a(left_end), .b(right_end));
endmodule
```

`RT_ALLOWED_CABLE_STOCK` and `RT_PREFERRED_CABLE_STOCK` also target a
`link_request` Cell; on any other cell they are an input error.

<!-- rt-example: tcl-link-request -->
```tcl
set_property RT_ALLOWED_CABLE_STOCK {example.fiber-3m.v1 example.fiber-5m.v1} [get_cells link]
set_property RT_PREFERRED_CABLE_STOCK {example.fiber-5m.v1} [get_cells link]
```

- `RT_ALLOWED_CABLE_STOCK` on the request cell is required. A request without
  it is an input error, and `RT_PREFERRED_CABLE_STOCK` never supplies stock.
  Clauses intersect as on a net. Every authored ID must name a known two-ended
  Cable specification with the request's exact interface names, each one link
  interface of one fixed terminal; otherwise the design is an input error.
- Stock choice is a resolved candidate. Allowed stock is enumerated in
  canonical ID order, last request least significant, nested inside each route
  candidate and charged to the same search budget. A candidate that a hard
  requirement rejects (for example a required route longer than the stock)
  rejects only that candidate. Without objectives the first feasible candidate
  wins; `RT_PREFERRED_CABLE_STOCK` ranks only within the allowed set and needs
  its manifest objective.
- The realized cable is the selected stock bound at the request's own instance
  path. Its length is that stock's authored length fact. Every net-level stock
  or mode clause and every other physical check sees only that realized cable.
- Its route comes only from an explicit `RT_REQUIRED_ROUTE` (with
  `RT_ROUTE_POLICY`) on the request cell. Without one the cable has no route
  assignment, and only the straight-line reach lower bound applies.
- The compiled design records each realization in the versioned section
  `link_requests` (`computwin.link-requests.v1`): the request path, the
  captured request specification, the selected stock and the origins of its
  stock clauses. The section is written only when a design has requests, so
  other designs keep their bytes. On source-free reopen the engine rechecks the
  encoding, the captured kind, the captured cable at the request path, stock
  compatibility, allowed-set membership, canonical order and sources. A present
  but empty section, or any other encoding, is rejected.

Power budgets name an explicit cell collection and an accounting scope; the scope
may be an ordinary HDL module without a hardware specification:

<!-- rt-example: tcl-power -->
```tcl
set_property RT_POWER_MEMBERS [get_cells -glob {compute_budget/racks*/unit}] [get_cells compute_budget]
set_property RT_MAX_POWER_MILLIWATTS 200000000000 [get_cells compute_budget]
```

`RT_POWER_MEMBERS` accepts typed `get_cells` references, not path strings or
preferences. Membership is an exact unordered set: repeated equal assignments
are idempotent and different assignments conflict. Members must be strict
descendants of the selected scope; ancestor/descendant overlap is an error.
Only listed members contribute. The engine never adds their children or sibling
infrastructure to an aggregate power fact. Separate budgets are independent.

Each member supplies integer-milliwatt `facts.power` and explicit
`facts.power_basis: "configured"` or `"rated"`. Configured means an authored
accounting envelope; rated means an authored rated component value. A budget
cannot mix these bases. Neither is measured consumption or a workload estimate.
Power facts without a basis remain valid unbudgeted inventory, but cannot
silently acquire a basis when evaluated. Unknown facts and arithmetic overflow
are errors, not infeasibility evidence. Known zero power and a zero cap are valid.

`RT_MAX_POWER_MILLIWATTS` is an inclusive upper bound; multiple caps accumulate
by their minimum while preserving all distinct source clauses. Both membership
and a cap are required. The 200 MW datacenter's explicit configured rack envelope
is 1,100,000,000 mW per member under a 200,000,000,000 mW endpoint-rack cap: 181
members fit and 182 do not. This does not assert total facility consumption.
Persisted assessment rows retain exact integer totals and typed membership
context; admission recomputes them from captured facts and normalized constraints.
They do not confer checked authority or replace enclosing artifact/source
integrity.

Reports render each budget as used power, cap, headroom, percent of cap and a
near-cap verdict, computed once from the exact integers. A budget is near its
cap when it uses strictly more than 80% of the cap
(`used * 100 > cap * 80`, evaluated without overflow for any `u64` cap);
exactly 80% is not flagged. The percent is shown with one decimal, rounded up,
so a flagged budget never prints `80.0%` and use is never understated, but
never above `99.9%` while any headroom is left: only a full budget prints
`100.0%`. The
80% threshold is a reporting heuristic for spotting thin margins, not a
hardware rating or a sourced derating rule, and it does not change
feasibility: only use above the cap is infeasible.
`validate --format json` carries the same rows as `power_budgets`, each with
`scope`, `basis`, `used_milliwatts`, `effective_cap_milliwatts`,
`headroom_milliwatts`, `percent_of_cap_tenths`, `near_cap_threshold_percent`
and `near_cap`. A family scoped to a repeated block also carries `placements`
and names the first scope. Each figure applies to one placement. The field
is omitted when there is one placement. A built graph reports the same
families as source validation. A persisted assessment lists its `members`
as groups, one per
specification and power fact: the first member in path order (`cell`), the `specification`, the
`count` of members and the `power_milliwatts` each draws, so `used_milliwatts` is the sum of
`count` times `power_milliwatts` and a budget over a repeated scope is as large as its distinct
kinds of members, never its members. A budget written in a repeated block names its scope at the
first placement and carries `placements`, the number of placements that have it (omitted when 1).
`computwin inspect MODEL --power-budget SCOPE --member-limit N` can read
one concrete scope by its canonical name, including a later placement of a
family. It checks and lists the exact members within the requested limit.
Each near-cap budget family is also a failed warning row of the
`verify.PowerBudgetNearCap` check, whose details are that row, in `build`,
source and built-graph `validate`, and `computwin target` validation; the summary counts it
and `--deny-warning verify.PowerBudgetNearCap` fails the run. A design whose
budgets are all at or below the threshold gets one passing row with the
count of concrete budgets.

A reference designator is the identifier printed on a board for one part
(RT-ARCH-799). It is an ordinary property of a part instance, authored in Tcl:

<!-- rt-example: tcl-reference-designator -->
```tcl
set_property RT_REFERENCE_DESIGNATOR U1 [get_cells board/pkg]
set_property RT_REFERENCE_DESIGNATOR C1 [get_cells board/coupling]
```

`RT_REFERENCE_DESIGNATOR` takes one cell and one text value. The cell must be an
instance bound to a specification, and the value is one token of ASCII letters,
digits, `_`, `-` and `.`. Two parts of one board cannot print the same
designator, at any depth below the board; the error names the designator and
both instances. A part belongs to its nearest enclosing board, and a part with
no board above it belongs to the design, so the same designator may stand on two
boards. The designator is carried with the other constraint obligations in the
persisted model. Board pin ids are terminal ids; comparing a routed board with
the design (RT-ARCH-796) reads the designator from there, and that comparison is
not part of this property.

### The tier of one switch: `RT_SWITCH_TIER`

A switch's tier is the `switch_tier` of its specification (RT-ARCH-744). One instance can take
another tier with `set_property RT_SWITCH_TIER spine [get_cells {top/s1}]`, so one part serves as
a leaf in one place and a spine in another without a second specification with the same hardware
facts; the other instances keep the specification's tier. The value is one of `access`,
`endpoint`, `leaf`, `spine`, `core`, `processor` or `compute`; any other value is rejected naming
the instance and listing these, and a target that is not a switch is rejected naming it. The
`nvlink` tier is not settable: it makes the switch an NVLink enclosure, a different kind of
node, so it stays the specification's. The property is carried with the other constraint
obligations, and the switch rows, the tier table, the checks and the graph lowering read the
instance's tier.

### Board parts: package, placement and no-connect

A part on a board (RT-ARCH-812) carries three board-level facts. The package is a
fact of the part, so it is in the specification; the placement and the
no-connect declaration are facts of one design, so they are Tcl properties.

The specification field `"package": {"footprint": "Package_DFN_QFN:QFN-56-1EP_7x7mm_P0.4mm"}`
names the library footprint verbatim. It is one nonempty string without control
characters or surrounding whitespace; CompuTwin does not resolve it, and the
object takes no other member yet. `source.reference` is the provenance of the
specification and no longer carries the footprint. A part with a `package` is a
board part for the no-connect check below. `inspect` of an `internal_component`
serves the footprint as the property `footprint` and the whole record in
`specification`.

```
set_property RT_PLACEMENT {12.8375 7.4 -90 top} [get_cells board/U1]
```

`RT_PLACEMENT` takes one cell and four values, `{x_mm y_mm rotation_deg side}`. `x_mm` and
`y_mm` are signed exact decimal millimeters (finer than a nanometer is refused,
as for `RT_CONNECTOR_POSITION_MM`) in the board's frame with the author's axes;
`rotation_deg` is a signed exact decimal between -360 and 360 with at most six
fraction digits; `side` is `top` or `bottom`. The cell must be an instance bound
to a specification and a second different placement of it conflicts. The value
is stored on the part's internal topology component (`placement`: `x_nm`,
`y_nm`, `rotation_udeg`, `side`) and `inspect` serves it as `placement_x_mm`,
`placement_y_mm`, `placement_rotation_deg` and `placement_side`. Nothing relates
a placement to a footprint or an outline yet.

```
set_property RT_NO_CONNECT true [concat [get_pins {board/U1/p3}] [get_pins {board/U1/p4}]]
```

`RT_NO_CONNECT` takes pins and the value `true` (delete the line to say a pin is
connected). Declared terminals are stored sorted on the component (`no_connect`)
and `inspect` of the `internal_port` serves `no_connect: true`; `list` with
`{"no_connect":true}` returns every declared terminal in one request. Two findings
refuse the design, each naming the part, the terminal and its pin: a terminal of
a part whose specification states a `package` that is attached to nothing and is
not declared, and a declared terminal (of any part) that is attached. A terminal
is attached when another endpoint is on its net or it is the end of a link or a
face of its owner. Parts without a `package` are never checked for undeclared
terminals, so switch ports, spare NIC ports and designs without board parts keep
their behavior.

Explicit network domains use typed pin collections independently of physical
containment. This allows different NICs on the same computer to belong to separate
planes:

<!-- rt-example: tcl-network-domain -->
```tcl
create_network_domain plane0
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {net/left/uplink[0]}] [get_pins {net/right/uplink[0]}]] [get_domains plane0]
set_property RT_MAX_HOP_COUNT 12 [get_domains plane0]
```

`create_network_domain` creates a distinct typed constraint object. `get_domains`
uses exact selectors by default, with explicit `-glob` or `-regexp` alternatives.
The same rule applies to `get_cells`, `get_ports`, `get_pins`, and `get_nets`:
each call takes one selector. To collect several paths, iterate with `foreach`
and `concat` the individual query results, as in the example above. An unmatched
list passed as one exact selector is rejected with this guidance; an unmatched
single selector returns an empty collection. Literal paths containing spaces
are looked up before the list diagnostic.
Duplicate, empty and unused declarations reject. Declaration identity and source
occurrences persist separately from membership and bound clauses. Model domain
keys use `domain:` plus an escaped name, distinct from canonical physical paths;
consumers must not infer physical ownership from these keys.

To require a proof that every terminal pair stays connected after up to one physical cable
placement fails, add `set_property RT_PROVE_CABLE_FAILURES 1 [get_domains plane0]`.
The value is a positive integer. All lanes on a failed cable disappear together. The checker
admits bidirectional cable paths and the switch forwarding steps retained in the sealed model.
Each terminal needs a surviving route to the same root. `computwin build` checks the witness
with Lean 4.19.0, and `computwin inspect` replays it and reports the domain, failure budget,
members and assumptions under `survivability_proofs`. A verified cut identifies the failed
cables. An inconclusive search or unavailable checker leaves the requirement unsatisfied.
The [four-dimensional hypercube](../../examples/proofs/survivable-hypercube) requests a
budget of three.

The existing cell form (`[get_cells plane]`) remains supported: all selected NIC
pins must descend from that exact authored cell. Named domains impose no such
ancestry restriction. `RT_REACHABILITY_TERMINALS` declares the mutually reachable
terminals in either form. Once domains are declared, every lowered network
NIC must occur exactly once across them; omitted coverage and overlaps fail.
Singleton domains must be explicitly authored.

A domain is a set of terminals of any part and any protocol, not only computer
NICs: the USB ports of a management host and the recovery port of each node form a
domain exactly as NICs do, with the same `create_network_domain` and the same
property (there is no second command and no per-protocol domain). A member is a
terminal of a specified part that a cable or a link ends on (it is a vertex of the
graph); a pin that names a terminal nothing ends on is rejected. The same checks
run over a domain of any terminals: the exact hop obligation (reachability and the
`RT_MAX_HOP_COUNT` bound, which fails with the domain named), and, as endpoints
are the members of the domains, the partition and bridge rules and the failure
simulator's required pairs. The coverage rule is about its subject: every logical
network port (a terminal with a `logical_index`) is in a domain, and a terminal
with no index (power, USB, a serial or debug protocol) is in a domain only if the
design puts it there. A path passes through a part only if the part forwards
(a switch, a net, or a part whose specification says `forwarding`), so a hub that joins the members is a part that says so:

<!-- rt-example: tcl-terminal-domain -->
```tcl
create_network_domain recovery
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {mgmt/usb[0]}] [get_pins {node/usb}]] [get_domains recovery]
```
 Separate domains limit required
pairs; they do not assert physical isolation. Without domain declarations the
existing validation-scope semantics remain in force. A domain can stand alone;
a hop cap requires an explicit domain.

Physical isolation is a separate explicit obligation, stated as a plane contract.
A plane is a set of failure elements (switches, crossbars, cables, cable assemblies,
lanes and racks); a contract judges a set of planes and requires chosen element
kinds to be disjoint between them:

<!-- rt-example: tcl-isolation -->
```tcl
set_property RT_PLANE_FROM_DOMAIN [get_domains plane0] [create_plane plane0]
set_property RT_PLANE_FROM_DOMAIN [get_domains plane1] [create_plane plane1]
set c [create_contract independent_planes]
set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
```

`create_plane` and `create_contract` return handles; `get_planes` and `get_contracts`
select them by name, `-glob` or `-regexp`. `RT_PLANE_FROM_DOMAIN` derives a plane from a
reachability domain: it starts at the switches the domain's terminals attach to and grows
along links, so a plane that claims a link also claims the switch at each non-endpoint end
(the closure rule). A trunk that one plane's switch reaches therefore makes the far switch
part of that plane, and a trunk crossed from the other plane makes it shared. `RT_PLANE_ELEMENTS`
lists members explicitly instead (repeated assignments accumulate). A `current_block` body
can contribute its relative cell, crossbar, assembly and lane members to a root-declared
plane. Each contribution applies at every placement of that block. Its member selectors
must belong to that body. Endpoints (computers and other terminals) are never plane elements.
`RT_CONTRACT_DISJOINT` takes the element kinds
(`switch`, `crossbar`, `cable`, `assembly`, `lane`, `rack`; a `cable` clause also covers cable assemblies)
that may not be in two planes of the contract; `RT_CONTRACT_ALLOW_SHARED` exempts named
elements, and `RT_CONTRACT_JUDGE_ENDPOINT_LOCAL true` judges endpoint-local cables and
assemblies like any other (by default they are exempt). A contract needs at least one plane.
Destination racks play no part: the contract is about shared switches and cables, not about
which rack a destination sits in.

A violation names the contract, the planes, and either the shared element (with the links that
pulled it into a plane that did not list it, `via`, and a `sample_pair` of two endpoints the planes
serve) or the crossing link, named by its two device ports, where one plane's link lands on a
switch of another. Every pair of planes is checked and reported. Rejections carry exact typed
obligation/source references.

A contract also states redundancy (RT-ARCH-742 slice B). Endpoints are the pair set: by default
every endpoint some plane serves, narrowed by `RT_CONTRACT_ENDPOINTS` (cells; an endpoint under a
listed cell is judged). Two endpoints are connected in a plane when switches they attach to are
connected through the plane's own switch-to-switch links; endpoints never carry traffic between
switches. `RT_CONTRACT_MIN_PLANES k` requires every judged pair connected in at least `k` planes
(finding `pair_below_min`: the pair, how many planes it is in, `k`, and how many pairs share that
count). `RT_CONTRACT_MAX_PLANES_LOST m` requires that no single element loses more than `m`
planes for any pair, and `RT_CONTRACT_MIN_PLANES` also requires every pair that had `k` planes to
keep `k` after any single element fails (finding `single_failure`: the element, the planes it is
in, the planes the sample pair loses and keeps, and the pairs affected). The elements failed are
the kinds in `RT_CONTRACT_FAILURE_KINDS` (default `switch crossbar cable assembly lane`; `rack`
and power feeds come with failure sets). Endpoint-local elements (all separated pairs contain one
endpoint) and elements in `RT_CONTRACT_ALLOW_SHARED` are not charged unless
`RT_CONTRACT_JUDGE_ENDPOINT_LOCAL true` asks for the former. A contract over one plane with
`RT_CONTRACT_MIN_PLANES 1` is the per-domain judgement: every cut that disconnects a pair is a
single point of failure. A link inside the fabric that only one endpoint depends on (the
internal link of a switch half that carries a management host) is still judged by the contract,
as degraded or critical; only an endpoint's own attachment is exempt. A losing cable bridge that no
contract records is named as not judged by the contract in the `graph.no_bridges` row, and counted
in `contract_unjudged_bridges`.

`RT_CONTRACT_MIN_PLANES k` with `N` planes and `RT_CONTRACT_MAX_PLANES_LOST m` (1 when absent) is
satisfiable under a single failure only when `k <= N - m`. With `k = N` (for example
`MIN_PLANES 2` over two planes, meant as "both planes intact") every element of every plane is a
`single_failure`. That is correct by definition and the contract stays valid, so `validate` adds a
`hint:` to the `graph.no_bridges` row (and lists it in `contract_authoring_hints`): "MIN_PLANES k
with N planes means any single failure in a plane violates it; for 'survive one plane loss' use
MIN_PLANES <= N - MAX_PLANES_LOST". A contract over one plane gets no hint.

```text
set_property RT_CONTRACT_MIN_PLANES      1 $c   ;# every pair stays connected on one rail
set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c   ;# no single element takes out both rails
```

Every finding line starts with its kind (`plane contract NAME: shared_element: ...`,
`crossing_link`, `pair_below_min`, `single_failure`), so a gate can match the kind and not the
wording. The single-failure pass is linear in switches plus links per plane (a Tarjan
decomposition with per-class endpoint counts), with no recomputation per element; only an
element in several planes, a plane with a multi-homed endpoint or an element that is not a star
of links is recomputed over the planes it touches, and the model records how many were.

<!-- rt-example: tcl-isolation-severity -->
```tcl
set_property RT_CONTRACT_SEVERITY warning [get_contracts independent_planes]
```

`RT_CONTRACT_SEVERITY` is set once per contract and is `error` by default. `warning`
accepts the contract's violations for a design that knowingly carries a shared risk. The
accepted findings are recorded in the model and rechecked on reload (see persistence
below); `validate` still lists each one under "Isolation findings" (`isolation_findings` in
JSON, one structured entry per finding: contract, severity, kind `shared_element`,
`crossing_link`, `pair_below_min` or `single_failure`, planes, message and the element, link,
ports, assembly, pair or planes it concerns), and
`validate` of a built graph lists the same findings, read from the persisted model. `target
describe`, `target brief` and `target session` carry them too, as `isolation_findings` (with the
budgets as `power_budgets`) in the description and the brief. Each accepted finding is also a
failed warning row of the `verify.IsolationIndependence` check, in `build`, source and
built-graph `validate`, and `computwin target` validation; the summary counts it and `--deny-warning
verify.IsolationIndependence` fails the run. A design whose declared contracts all hold gets one
passing row.

Reachability cannot tell a crossed trunk leg from a straight one, so the intended port pairing
of two tiers is a separate obligation, a wiring rule (RT-ARCH-812). The shuffle itself is
authored as reusable Verilog (`assign down[l] = landing[8*l + s]`); the rule checks the built
graph against the pattern it was meant to have:

<!-- rt-example: tcl-wiring -->
```tcl
set rule [create_wiring_rule trunks]
set_property RT_WIRING_FROM [get_pins -glob {racks*/leaf/up*}] $rule
set_property RT_WIRING_TO [get_pins -glob {spines*/spine/down*}] $rule
set_property RT_WIRING_PATTERN full_bipartite $rule
set_property RT_WIRING_MAP {p; d} $rule
```

`RT_WIRING_FROM` and `RT_WIRING_TO` are `get_pins` collections of pins of switch or computer
ports; a pin of a passive part (a trunk assembly, a panel, a shuffle) is refused, because the
rule compares device ports end to end through whatever passive parts lie between them (the
built connections already are end to end, so a pattern authored inside a passive part is
verified at the switches and the part's own ports are never compared). Ports are numbered by
the sets themselves, in natural order of their paths (digit runs compare as numbers): a
device's ordinal among the distinct devices of its set (`d`) and a port's ordinal among that
device's pins in the set (`p`). `RT_WIRING_PATTERN` is one of:

- `full_bipartite`: every from device meets every to device once. `RT_WIRING_MAP` is two
  integer expressions `TD; TP` (the to-device and to-port ordinals) over `d`, `p`, `nd` (the
  number of from devices) and `np` (ports per from device); the default `p; d` is the Clos
  trunk, from port `p` of device `d` to port `d` of to device `p`. Both sets must be
  rectangular and the map a bijection.
- `one_to_one`: the flat ordinals pair up. `RT_WIRING_MAP` is one expression `J` over `i` and
  `n` (the set size), default `i`, and must be a permutation; the sets must be equally large.
- `explicit`: `RT_WIRING_PAIRS` lists `from to from to ...` single-pin collections; every from
  port appears once.

Expressions are integers with `+ - * / %` (truncating), unary minus, parentheses, decimal
constants and the names above, evaluated in the engine; there is no Tcl callback. An unknown
name, a division by zero, a result outside the to set, a map that is not a bijection,
unequal set sizes and an unknown pattern are refused with the rule named. The check indexes
the built connections once and visits each from port once, so it is linear in the ports
checked. A finding line starts with its kind: `wiring_mismatch` (the from port, the port the
pattern says it reaches and its actual far end) and `wiring_missing` (a from port with no
link), as `wiring rule NAME: wiring_mismatch: from port ... should reach ... but is wired to
...`. `RT_WIRING_SEVERITY` is `error` by default, which refuses the design; `warning`
accepts it and lists the findings with the plane contract findings under "Isolation
findings" (`isolation_findings` in JSON, with `contract` the rule name, no planes, and
`from_port`, `expected_port` and `actual_port`):

<!-- rt-example: tcl-wiring-severity -->
```tcl
set_property RT_WIRING_SEVERITY warning [get_wiring_rules trunks]
```

The fixture is `examples/designs/dual-rail-clos/constraints-wiring.tcl`; it passes, and the
`CROSSED=1` build fails with a `wiring_mismatch` naming the crossed leaf port even with no
plane contract loaded.

Explicit connection segment IDs are an unordered exact membership set, checked
against connector-traced cable identities; traversal supplies route order.
Missing, extra, duplicate and partially identified segments reject. Pre-cutover
comparison inputs with neither explicit connector identities nor segment lists
retain unmodeled membership; their absence does not prove exact membership.
Native Verilog output always supplies explicit cable-instance identities.

`RT_MAX_HOP_COUNT` is a positive inclusive bound on shortest-path **GraphIR edge
count**, matching the 200 MW source's documented metric (including port/crossbar
traversal edges). Multiple caps intersect by their minimum and preserve source
clauses. A two-cable path through one switch takes four edges; a passive panel
chain is one composed endpoint edge even with multiple physical cable segments
and parallel strands. This is not a count of switches or purchased cables.
The engine builds the production graph and applies its shared exact terminal
path-bound checker. Known unreachable pairs and over-bound paths have distinct
hard-rejection diagnostics; missing/unsupported terminal bindings are input
errors, not infeasibility proofs.

The binding surface accepts direct specified-computer scalar or indexed NIC
pins. They may be fixed or a selectable port-pool slot. A pool pin denotes the
terminal chosen by the current port candidate. Persisted pool pin evidence must
equal the persisted selected port. Wrapper/export selectors and whole vectors
fail explicitly. Domain coverage applies to every lowered NIC terminal,
including a permitted pool member left unattached. No pin can name such a
member, so a spare pool member under explicit domains is an input error.
Domain identities survive in the system model and GraphIR. Persisted admission
reprojects domains and reruns exact bounds; these checks do not confer checked
source/refinement authority.

These are CompuTwin properties, not vendor-standard property names. The native
property registry owns each property's type, unit, applicability, multiplicity,
phase and enforcing validator. Initial property families cover physical slot/
position, logical-to-physical port binding, configured link mode/rate, cable
stock/reach and physical route/isolation requirements. Each admitted property
must have an exact enforcement path; unsupported families remain rejected.

Specification facts are immutable. Module/library defaults are explicitly
marked defaults; instance assignments replace defaults only for configurable
fields. Hard constraints accumulate and must all hold. Conflicting hard
assignments fail regardless of file order; repeated identical assignments are
idempotent. File order is never a last-writer-wins override mechanism.

Constraints bind to exact instances. Two instances of one module, including
generated instances, carry independent assignments; editing one clause changes
only its target's placement while every other clause and the wiring stay
identical. `RT_RACK_U` and the system model's `RackPlacement` are the only
placement the engine emits; client workload placement is never an engine output.
Rejections name the affected instance and, as applicable, the conflicting typed
clauses with their file/line references, the missing fact (`incomplete_facts`,
never infeasibility) or the unsupported property. The executable example is
`crates/fabric-engine/tests/verilog_instance_constraints.rs` on the
connectivity-identities fixture (RT-ARCH-123).

Preferences are separate registered `RT_PREFERRED_*` properties, with ordered
acceptable alternatives. They cannot change allowed sets, pin maps or selected
fixed models. Their ordering is defined in the resolution contract below.

Run constraint scripts in a bounded Tcl environment: engine-provided typed
commands plus deterministic list/control expressions. Host I/O, subprocesses,
network access and undeclared `source`/package loading are unavailable. The
manifest owns source loading. Hash scripts and evaluator/profile versions and
normalize evaluated obligations for provenance. This uses Tcl parsing and
quoting rules rather than a custom Tcl-looking parser.

<a id="resolution"></a>
### Module-scoped constraints: `current_block`

`current_block <module> { body }` authors constraints once for every placement of a module, in the
style of SDC `current_instance` (RT-ARCH-814 step 4b.3). `<module>` is an authored module name, the
top module included. The body runs once for each distinct *term* of that module (each distinct
parameterization is one term), never once per placement, in a fresh local variable scope (`global`
reaches the script's variables), and the build then repeats each clause over the placements of the
term in flat instance order. A hall of 4,608 computers placed 64 times costs the body's commands
once. Clauses outside any block keep their absolute paths and meaning.

```text
current_block rack {
    set_property RT_RACK_U 28 [get_cells panel]
    set_property RT_ROW [current_block] [get_cells {trays[0]/unit}]
}
```

- **Relative paths.** Inside a body `get_cells`, `get_pins`, `get_nets` and `get_ports` resolve
  against that term. An exact selector may name an object at any depth below the block
  (`rows[3]/row/racks[1]/unit/trays[0]/unit`); it is matched against the term's cells at `/`
  boundaries, then the child term, the same rule the build uses. A path that names nothing is an
  empty collection. The last element is resolved in this order: a pin, net or port by its whole
  name (the bus, `u/data`); otherwise, if it is `<base>[<integer>]` (the integer written in plain
  decimal, a minus sign for a negative one, no `+` and no leading zero), `<base>` is a bus of that
  kind in scope and the index lies inside its declared range (`offset` through `offset + width - 1`,
  whichever way `[7:0]` or `[0:7]` runs), that bit. An index outside the range, or no such bus, is
  the empty collection. A bus is one object of the block with a width and a range; a bit is never
  listed, it is created when a script first selects it, so a million-bit vector costs nothing until
  a bit of it is used. `get_cables`, `get_lanes` and `get_crossbars` follow the same rule. Hierarchical
  objects from the root are not visible, and neither are the objects of another block.
- **Patterns match the block's own level only.** `-glob` and `-regexp` see the block's own cells
  (their rendered relative path, which can hold several segments such as `rows[3]/row`), the pins
  of those cells with their bits, and the block's own nets. A pattern never reaches a grandchild.
  A pattern is matched against bus names, and against the bit names (`bus[i]`) of every own-level
  bus whose name can begin a match: a glob is anchored, so the literal text before its first
  metacharacter must be a prefix of the bus name (or the bus name a prefix of it); a regexp is
  unanchored unless it starts with `^`, so an unanchored regexp sees the bits of every bus. Bits
  are enumerated lazily for one query, at most `constraint_pattern_bits` of them (default
  1,000,000): a query that would enumerate more fails naming the bus, its width and the selector,
  and tells the author to select by exact name and index. The result is sorted by name, a bus
  before its bits.
  This is the SDC convention for patterns without `-hierarchical`; there is no `-hierarchical`
  option, so count what a child holds from the block that owns it, or probe exact paths in a loop
  until `get_cells` is empty.
- **The block itself.** `[current_block]` with no arguments inside a body returns the block as a
  cell. It is valid only as a cell-reference value (`RT_ROW [current_block]`); as a `set_property`
  target, outside a body, or nested it is an error. A nested `current_block`, an unknown module and
  a leaf part with no cells are errors; a module the sources declare but this elaboration does not
  place (a generate branch not taken) runs its body zero times. `create_plane`, `create_contract`
  and `create_wiring_rule` are not supported inside a body yet (isolation is step 7).
- **Frames: a position and a rotation.** A cell's frame is "turn by `RT_ROTATION_DEG`, then move by
  `RT_POSITION_MM`", written in the frame of the block that authored it, and frames compose along the
  chain: `pose(C) = pose(origin(scope(C))) then frame(C)`. `RT_ROTATION_DEG` takes decimal degrees
  (`22.5`, `-90`; at most six fraction digits, within -360..360, stored as exact integer
  micro-degrees like the board property `RT_PLACEMENT`), is counter-clockwise seen from above, about
  the vertical (y) axis through the cell's own origin, so `+x` goes to `-z` and `+z` to `+x`. It may
  target any cell, is a singleton, is relative to the block that wrote it, and a cell's position and
  rotation come from the one block that owns its frame (two blocks that rotate, or place, one cell
  conflict). A cell with a rotation and no position has the offset zero; a position alone is not
  turned. The absolute turn of a cell is the sum of the turns along its chain, reduced to
  `[0, 360)` degrees. It is stored on a rack as `rotation_udeg` (absent when zero), with the
  position, and the facing a row authors is stored on the rack turned into world directions
  (`rack_face_geometry`); the rack's `envelope_mm` stays its own width, depth and height (width
  across the front) and does not turn, so the derived connector positions follow the turned facing.
  Arithmetic: offsets are whole millimeters; a rotated offset is `(x cos t + z sin t, y,
  -x sin t + z cos t)`. Quarter turns (0, 90, 180, 270 degrees) are exact integer swaps and sign
  changes. Any other angle uses a deterministic sine and cosine computed in pure Rust integer
  arithmetic (a Taylor series in 2^-60 fixed point; not the platform `libm`, so every platform
  gives the same bits) and the whole chain is composed without rounding: each rack's position is
  rounded once, to the nearest millimeter with ties away from zero, at the end of the chain. With no
  rotation anywhere the result is the integer sum of the offsets, as before. Admitted: any angle on
  a frame whose racks have no authored facing and whose subtree has no authored connector
  position (`RT_CONNECTOR_POSITION_MM`) or fixed route (`RT_ROUTE_POLICY`, `RT_ROUTE_SEGMENTS`);
  quarter turns everywhere (a facing turns with the rack and derived connector positions follow
  it; authored connector positions are absolute building coordinates and no frame moves them).
  Refused: an angle that is not a quarter turn above a rack with a facing, or above an authored
  connector position or fixed route, with an error naming the frame and the rack or pin and the
  words "only quarter turns are supported above authored face geometry". Mirroring and face
  geometry at arbitrary angles are not supported.
- **Frames that turn in three dimensions: `RT_ORIENTATION_AXES` (RT-ARCH-820 stage a).**
  `RT_ORIENTATION_AXES {x {..} y {..}}` gives where the cell's own `+x` and `+y` point, as two
  vectors in the frame of the block that wrote it (`set_property RT_ORIENTATION_AXES {x {1 0 0} y
  {0 {1 1} {0 1}}} [get_cells {faces[3]/pod}]`); `+z` is `x cross y`, so the frame is a rotation
  and never a mirror. A component is an integer `n` or a pair `{a b}` meaning `a + b*phi`, `phi` the
  golden ratio (`phi^2 = phi + 1`); the 60 rotations of the icosahedron have axes of exactly this
  form, so a design authors them in small integers (each integer within -1048576..1048576) and
  nothing drifts. The engine checks, exactly, in arithmetic over `a + b*phi` (zero only when both
  integers are zero, since `phi` is irrational): both vectors are nonzero and their dot product is
  zero. A pair that is not orthogonal is an error naming the cell and both vectors; the engine
  never adjusts an orientation. The property is a singleton, relative to the block that wrote it,
  on any cell, and one block owns a cell's frame; `RT_ROTATION_DEG` and `RT_ORIENTATION_AXES` on
  one cell are a conflict (a cell turns by one of them) and a cell with axes and no position has
  the offset zero. A frame is still "turn, then move" in the frame of its block. The stored frame
  row (a `PlacementFrames` row) holds what was authored, exactly, and never the matrix:
  `{"offset_mm":[0,99479,160961],"axes":{"x":[1,0,0],"y":[0,1,[0,1]]}}` (a component is an integer
  or `[a, b]`); a yaw frame keeps `{"offset_mm":..,"rotation_udeg":N}` and the two keys are never
  both present. A pose is either a yaw (a chain of `RT_ROTATION_DEG` frames, composed exactly as
  before, so every design without axes gives the same bits) or, from the first frame with axes
  down, a 3 x 3 matrix of Q60 fixed-point numbers (the value times 2^60): the unit vectors along
  `x`, `y` and `z` (components evaluated with `phi` at 2^-120, a deterministic integer square root,
  one division, rounded to nearest with ties away from zero), and a product of two matrices rounds
  each entry once from the exact 256-bit sum of three products, with no renormalization. Positions
  stay unrounded until the one rounding at the end of the chain. A rack whose absolute orientation
  is not a yaw stores `orientation`, its nine Q60 entries as decimal strings, row-major, in place
  of `rotation_udeg`; the columns are the images of the rack's `x`, `y` and `z`. Refused under a
  frame with axes (face geometry and reach assume a vertical axis; they are frame-relative in
  RT-ARCH-820 stage b): a rack with a facing, an authored connector position, a fixed route, and a
  rack with an envelope (the reach region is a box over the floor), each with an error naming the
  cell, the frame and the words "RT-ARCH-820 stage b". A rack that authors none of those may sit in
  any orientation. The icosahedron's 60 rotations, from a 5-fold and a 3-fold generator authored as
  axes, close at 60 under composition, and an entry stays within `k * 2^-59` of its exact value
  after `k` frames (measured about `k * 2^-61.6`).
- **Positions are relative to the block.** A clause is evaluated against its term, so `RT_POSITION_MM`
  written in a block is an offset from that block, even when a cell between the block and the target
  is itself positioned. The build adds the origin of the block, which is the absolute position of the
  nearest ancestor-or-self of the block that has an `RT_POSITION_MM` clause (zero when there is
  none): `absolute(C) = value(C) + origin(scope(C))`. `RT_POSITION_MM` may target any cell. On a
  specified Rack it places the rack; on any other cell (a hall, a row) it is a frame only and places
  nothing itself. A cell has at most one position clause. A clause outside any block is absolute, so
  a script without `current_block` places every rack exactly as before.
- **Domains belong to the block that declares them.** `create_network_domain` inside a body creates a
  domain owned by that block, named `<scope path>:<local name>` in the model (`DC/HALL:plane0`; the
  top block's scope path is empty). Domain names inside a body cannot contain `:`. A plain
  `get_domains name` sees the block's own domains; `get_domains <relative cell path>:<name>` names a
  domain of a scope below: the cell path is walked like a cell path (a path that names no cell is an empty
  collection) and the domain is checked after every body has run, so blocks may be written in any
  order and a domain that scope does not declare is an error at the line of the reference. A domain
  declared at the root keeps its name and cannot be seen from a block, and a block's domains cannot
  be seen from the root.
- **Domain inclusion composes membership per scope.** `RT_REACHABILITY_TERMINALS` accepts pins and
  such domain references together, and the domain's members are its own pins plus the members of every
  included domain. This is how a domain over thousands of terminals is authored in a handful of
  commands: each scope lists its children, never every pin. A domain is included by at most one
  domain, and only domains of scopes below can be included, so inclusion cannot cycle. An included
  domain is a piece, not a claim: it contributes members to the domain that includes it and is not a
  domain of its own in the model (no name, no reachability obligation). Only a domain that nothing
  includes is checked, with the union of the pins of its own terminals and of every domain it
  includes. A piece cannot carry another requirement (`RT_MAX_HOP_COUNT`).
- **Ownership.** A domain is owned by the deepest scope that holds all its terminals. A domain
  declared in a block whose terminals all lie below one child cell is an error naming the child's
  block: declare it there. A hall of one row, or a row of one rack, therefore declares no domain of
  its own and lets the row's or the rack's stand for it; the 2GW and 200MW scripts do this with a
  count.
- **Conflicts and origins.** Two clauses on one target and singleton property must agree: equal
  clauses (and, for positions, equal scopes) merge their origins, unequal ones are one hard conflict
  naming both lines, which is how a root clause and a block clause, or a parent block and a child
  block, conflict. Cumulative properties keep every clause. An obligation or an error raised in a body
  reports the file and line of the command inside the body, not of the `current_block` line. A
  persisted constraint set records the authoring placement of every block clause in `scope`.

The evaluator also writes, next to the object snapshot, a block section (the terms of the block
tree with their own cells, the pins of those cells and their own nets, the sum of the terms' own
objects and never the number of instances), and returns scoped clauses (`SO`), scoped domain
declarations (`SD`) and inclusions (`SI`) besides the root records. A caller that supplies no block
structure (captured replay, the object-list entry points) rejects `current_block` with an error that
says so.

## 6. Automatic choices without changing Verilog semantics

Verilog parameters are constants at elaboration. No `auto` values or solver
calls execute inside HDL. The build manifest separates fixed `parameters` from
explicit finite `parameter_domains` for top-level design parameters. The same
parameter may not appear in both. A domain is an authored ordered list of
known integer/string values; topology generators expose relevant choices as
ordinary top parameters. No domain is inferred from a workload or missing fact.

The execution contract is:

1. Load specifications, HDL and the manifest; check domain types/bounds and
   required inputs. Preserve normal source parameter defaults unless the build
   explicitly supplies a fixed value or a domain.
2. For each eligible parameter assignment, elaborate an ordinary concrete design.
3. Bind its constraint objects, then resolve declared port-pool, cable-stock,
   placement and routing choices in the engine. Explicit wiring and immutable
   specifications remain fixed. Constraints that target absent objects make that
   candidate invalid; unknown fields are design errors, not silent exclusions.
4. Validate every hard obligation, rank feasible realizations and emit the chosen
   system model with the exact assignment and decision evidence. There is no
   recursive solve/elaborate feedback or hidden read of the old YAML intent.

This specifies meaning, not mandatory brute-force implementation. Native solvers
may prune candidates or prove optimality, but must preserve these semantics and
prove the selected candidate satisfies all hard constraints. Use an ordered
manifest `objectives` list to rank named registered preferences lexicographically;
within each preference use the authored alternative order. For each objective,
compare the vector of alternative ranks ordered by canonical `(target, cable)`
identity lexicographically; do not sum scores across objects. A feasible value
absent from a preference list has rank equal to that list's length, so preferences
never exclude otherwise permitted choices. Undeclared objectives are errors. Break remaining ties by canonical parameter assignment and typed
physical identity, not hash-map iteration or tool-specialization names. A fixed
build with no objectives still has deterministic tie-breaking.

Native resolution has no tier solver and makes no count-minimality claim; counts
come only from authored parameters and domains. Its guarantee is narrower and
exact: the published design is the rank-least feasible member of the complete
finite candidate set, and an exact tie keeps the first candidate in canonical
order. Under `RT_CONTRACT_SEVERITY warning`, feasible candidates with fewer
accepted isolation findings rank before the objectives, so warning selects what
error would whenever a clean candidate exists. Without objectives the search
stops once the selected candidate has no findings; otherwise it is complete and
budgeted, as for objectives. A warning-severity design with no clean candidate
therefore lowers and validates the whole choice set, not just the first
feasible candidate, and is bound by the resolution candidate budget
(`ResolutionLimits::max_candidates`, 4096 by default) and the search watchdog:
a choice set larger than the budget is a resource-limit error, not a
truncated search. Each feasible candidate's finding count is
recorded (`isolation_findings`, written only when nonzero, under
`isolation_encoding`), and reload rechecks that the selection is the recorded
optimum, counts included. Under `--constraints warn` (RT-ARCH-814 decision 27) a feasible
candidate with an over-budget optical link or an over-bound latency domain carries the count of
those findings (`constraint_warnings`, written only when nonzero, never under `strict`), and the
order of feasible candidates is: fewest accepted isolation findings, then fewest constraint
warnings, then the authored objectives, so an authored preference never outranks a finding or a
warning. Without objectives the search stops only at a candidate with neither. Reload recomputes
the selected candidate's count and refuses a tampered one. Every authored assignment is recorded with its verdict, so the selection
can be rechecked from persisted evidence alone
(`crates/fabric-engine/tests/verilog_resolution.rs`). Requirements must not map
production-wide count minimality to this path
(`formal/tla/prd/check_traceability.py`, RT-ARCH-077).

Port pools are resolved choices:

- Every complete pool assignment is a candidate in canonical order, lowered
  and validated by the ordinary native path. Pinned ports stay fixed.
- A known connector or mode mismatch on a pool-selected terminal rejects only
  that candidate. The same mismatch on a fixed pin map is a design error, and a
  missing connector fact is a missing-fact diagnostic, never infeasibility.
- `RT_PREFERRED_PORT` ranks pool alternatives. It contributes one rank per
  clause and cannot enlarge the pool. A preferred terminal outside the pool, or
  a preference on a fixed pin map, is invalid input.
- Chosen ports and ranks persist with source references, and are rechecked on
  source-free reload: coverage, pool membership, no reuse, the backing binding,
  the realized wiring and the authored order.
- Aggregate-bandwidth and hop/domain validators accept pool pins. Each port
  candidate is checked with exact integer bandwidth arithmetic or the exact
  graph hop bound. Persisted validator pin evidence must equal the selected
  port.

Device and cable-mode alternatives are resolved choices:

- `RT_ALLOWED_DEVICES` on exact `get_cells` targets is a hard, unordered set of
  permitted specification IDs for the bound device. It overrides preference. A
  reordered restatement of the same set is idempotent, and the obligation
  records the sorted set.
- `RT_PREFERRED_DEVICE` on exact `get_cells` targets orders acceptable
  specification IDs and ranks only as a declared manifest objective. Unknown or
  incompatible IDs are input diagnostics, never feasible or infeasible verdicts.
  Device assessments persist the instance path, selected specification and
  rank, separately from cable preference records.
- `RT_PREFERRED_MODE` on a `get_nets` target orders acceptable cable modes for
  that net's cables. Each assessment cites its authored clause and is recomputed
  on reload.

Rack-unit placements under `RT_ALLOWED_RACK_U` are resolved choices:

- Each complete assignment of unpinned targets is a candidate. Candidates are
  ordered by canonical target path, then ascending start unit, and nest inside
  each port candidate. Each one is validated by the unchanged native capacity
  and overlap checks.
- `RT_RACK_U` pins a target. A pin outside the permitted set, an empty set,
  capacity overflow or overlap rejects only that candidate. A missing
  `rack_units` fact or a missing rack ancestor is an error, never infeasibility.
- `RT_PREFERRED_RACK_U` ranks start units and contributes one rank per clause in
  canonical target order. It cannot enlarge the set.
- Persisted decisions and ranks are rechecked on reload. The recheck covers
  target coverage, set membership, pin agreement, the realized
  `device_rack_placements`, the authored order, and agreement with the recorded
  canonical optimum: the first feasible candidate with the fewest accepted
  isolation findings, then the fewest constraint warnings (`warn` only), then the least rank.
- Permitted placement supplies no world position, row or connector geometry.

Permitted cable routes under `RT_REQUIRED_ROUTE` are resolved choices:

- `RT_REQUIRED_ROUTE` targets exactly one Cable cell and lists the hard set of
  permitted routes. Each route is one Tcl list item of distinct pathway segment
  identities in canonical single-space spelling. `RT_ROUTE_POLICY` is still
  required, and `RT_ROUTE_SEGMENTS` pins a route.
- Candidates are ordered by canonical cable path, then lexicographic segment
  list, and nest inside each placement candidate. Each one goes through the
  unchanged fixed-route assessment. A blocked or invalid route, a pin outside
  the set, or an empty intersection rejects only that candidate. Unknown
  connector positions or stock are missing facts, never infeasibility, and an
  unknown segment identity is an input error.
- `RT_PREFERRED_ROUTE` ranks routes within the permitted set, one rank per
  clause in canonical cable order. It cannot enlarge the set.
- Selected routes and ranks are persisted and rechecked on source-free reload,
  against the same recorded canonical optimum (fewest accepted isolation
  findings, then fewest constraint warnings, then least rank). No route is synthesized from pathway costs or
  drawings.

Resolved placement and route decisions are source-bound. Each persisted
decision carries `sources`: the sorted distinct producer-reported origins
(document and line) of every authored clause that bounded it, that is the
`RT_ALLOWED_RACK_U` or `RT_REQUIRED_ROUTE` sets and any `RT_RACK_U` or
`RT_ROUTE_SEGMENTS` pin. Each persisted preference assessment carries the
origins of its one `RT_PREFERRED_*` clause. The explanation of a decision is
therefore "permitted by these lines, fixed by this line, ranked by that line",
never a free-text rationale. On source-free reload the engine recomputes these
origins from the normalized constraint set and rejects a decision whose cited
sources differ, are empty or name a document that was not a producer input.
Sources explain a decision; they do not change which values are permitted.
Port-pool decisions are source-bound too: each persisted `PortChoice` names
the `specification` whose declared pool permits its terminal, and cites the
origins of the `RT_PHYSICAL_PORT` clauses that pinned it, none when the engine
chose it. Each port preference assessment cites its one clause. On reload a
cited origin must belong to a pin clause for that terminal that can name the
slot: a top-level port alias, or an instance pin on that owner's interface.
Every persisted model carries `resolution_encoding:
computwin.resolution-evidence.v1`; any other token, or none, is rejected with the common
`found <found>, accepted <accepted>` message. Evidence with no port, route or
placement decision has no `sources` field.

A model also carries `isolation_encoding: computwin.isolation-findings.v1`. Its accepted
findings, for a design that declares an `RT_CONTRACT_SEVERITY warning` contract or an
`RT_WIRING_SEVERITY warning` wiring rule, are in
`isolation_constraints.findings`. Reload recomputes the findings and rejects a model whose
persisted findings differ, any other token, and finding counts on a design without a `warning`
contract or wiring rule.

Plane contracts are checked per candidate under these choices. When
a candidate's realized planes share an element the contract requires disjoint, only
that candidate is rejected. Explicit wiring-domain coverage includes permitted
pool members left unattached (section 5): narrow the pool or drop explicit
domains rather than leave a spare uncovered.
  It does not drive routing or isolation search.

Resource limits bound elaboration and search. Distinguish invalid input,
unsupported obligation, missing fact, infeasible and budget/timeout results.
Do not report infeasible without discharging all candidates or a sound solver
proof. A partial search cannot claim the preferred realization; publish success
only when feasibility and the requested ranking are established. Diagnostic
partial results are not final system models.

<a id="identity"></a>
## 7. Hierarchy, identity and engine output

Store hierarchy as typed path segments: instance/generate-scope identifiers and
explicit generate indices. Present EDA-style hierarchical paths for constraint
queries, with a canonical reversible escaping of separator characters and
identifier literals. Escape before concatenation; do not recover ownership or
indices by splitting a display string. Reject ambiguous or noncanonical selector
spelling. A formatting/round-trip fixture must cover slashes, dots, brackets,
escaped Verilog identifiers and generated arrays before profile acceptance.

Identity derives from authored hierarchy and component/terminal IDs. Tool-generated
parameter-specialization hashes are implementation details. Parameter changes
preserve unaffected instance identity; renaming a source instance changes that
identity unless a separate explicit identity mapping is authored. No implicit
rename matching or ordinals inferred from names.

A failure unit is a hierarchy scope: a path, and everything under it. Failing a scope
fails the vertices of the devices at or below the path, every cable whose instance path
lies below it, and every cable mated to a face of a passive part (a panel, a shuffle part,
a breakout cassette) at or below it. A device is the scope that owns its vertices, a passive
part is the scope that owns its face cables, a cable is the smallest scope, and a shelf, a
frame, a rack or a spine hall is any path prefix the design's instances share; no
specification or new failure kind is needed to name one. `computwin simulate --fail-scope
PATH` applies the rule; a path that names no hierarchy node, cable or passive part is an
error that lists the nearest names.

The elaborated design is the frontend interchange. The engine's system model is
the public output for memdev, viewers and other clients; do not call an intermediate
Yosys netlist the complete physical system model. Physical containment follows
specification roles, not every composition scope. Retain all source identities,
parameters, loaded files, specifications, constraints, normalized obligations,
solver decisions and tool versions in evidence. Native validation/refinement
owners remain authoritative. A change to any bound input invalidates its receipt.

<a id="acceptance"></a>
## 8. Implementation and cutover acceptance

RT-ARCH-120 implements language/project loading; 121 implements typed component
schemas and bindings; 122 implements net/physical lowering; 123 implements the
constraint evaluator/registry; 124 implements staged resolution; 125/126 exercise
libraries and the rack-to-chip design; 127/128 prove parity and trust; 129/131
ship the product workflows and layout; 130 removes the old authoring path.

The following decisions are fixed: standard structural HDL, a real elaborator,
ordinary modules/ports/generate, explicit specification bindings, a netlist-to-
physical boundary, Tcl object/property conventions, finite pre-elaboration
parameter choices, exact native validation and language-independent clients.
Remaining implementation work includes complete typed field/property catalogs,
canonical path escaping fixtures, solver integrations and resource budgets.
Each addition needs positive and negative acceptance; it cannot quietly change
the conventions or introduce an alternate topology language.

Require a self-contained minimal fabric and the eight-server rack-to-chip
example with actual specification and constraint files. Verify every component
owner, physical endpoint and internal interface, including bus versus cable
semantics, parameter variants, pin binding, conflict and missing-fact failures.
Prove syntax with real Yosys/Tcl tools and physical correctness with independent
native oracles. Syntax checks do not confer checked physical authority.

The migration from YAML intent to Verilog is complete: the YAML, Starlark and
mate-key paths, their code and their documentation are removed, with no
compatibility period. Changes to this contract still require the
exact-candidate `make test-k8s` gate.

### Explicit facility geometry and fixed cable routes

A specified Datacenter may own one typed `physical_context` containing `facility`,
`pathways` and `route_policies`. Native geometry uses meters in one explicitly
authored world coordinate frame: x/z are the floor plane and y is vertical. The
world origin is shared by all context coordinates and connector clauses; viewer
layout never establishes that origin. Two-dimensional obstacle footprints use
x/z and occupy the associated room's vertical column. Three-dimensional boxes
use their declared bounds. Import paths describe provenance; this declaration
does not load or attest an external CAD file.

`RT_CONNECTOR_POSITION_MM` assigns a signed integer `{x y z}` to an exact scalar
or indexed Pin in that same world frame. It requires a fixed terminal binding
that identifies exactly one realized physical connector. An exported pin is
usable only if lowering retains that exact interface-to-connector mapping;
unmapped or ambiguous exports and selectable terminal pools are rejected.
Coordinates are not device centers or rack-relative positions. Two clauses
addressing the same connector must agree.

`RT_ROUTE_POLICY` and `RT_ROUTE_SEGMENTS` are required companions on an exact
specified Cable Cell. The latter is an ordered list of distinct explicit pathway
segment IDs. Each stored segment polyline has a direction, and consecutive
endpoints and node labels must agree; segments are never silently reversed.
These clauses select one authored physical segment of a cable path, not a logical
net or an entire multi-cable connection.

<!-- rt-example: tcl-route -->
```tcl
set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/left/uplink]
set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/right/uplink]
set_property RT_ROUTE_POLICY fixed [get_cells site/cable]
set_property RT_ROUTE_SEGMENTS {first second} [get_cells site/cable]
```

Fixed and permitted routes are inspected, never selected by an objective, so
`RT_ROUTE_POLICY` must name a policy with `"objective": "manual"`. Any other
objective, including the default `shortest_valid`, is an input error naming the
policy and the cable (RT-ARCH-754).
A route policy may author `"service_allowance_mm"`, a whole number of
millimeters for service loops and bends. An assigned route is feasible only
when the cable stock covers the route length plus that allowance. The default
is 0, an exact comparison; no allowance is ever assumed (RT-ARCH-754).
Rack and device face geometry (RT-ARCH-807) derives connector positions so cable
reach is assessed exactly without a coordinate per pin. It is authored in the
specifications, never assumed, and an unauthored fact leaves reach unassessed:

- A rack specification carries `"rack_geometry": {"u_pitch_mm": "44.45",
  "u_origin_mm": "100"}`, the height of one U and of the bottom of U1 above the
  floor, plus authored `width`, `depth` and `height` facts.
- A row specification carries `"rack_facing": "+z"` (`+x`, `-x`, `+z` or `-z`),
  the world direction the fronts of its racks face; a rack takes it from the row
  named by `RT_ROW`. The rack's `RT_POSITION_MM` is then the floor-level center
  of its footprint.
- A rack-mounted device or panel specification carries `"port_geometry"`, a list
  of entries `{"face": "front", "terminals": ["p0", "p1"], "x_mm": "-45",
  "y_mm": "10", "x_pitch_mm": "30"}`. The first terminal is at (x, y) and each
  next one a further pitch along, so one entry describes a row of ports and a
  single-terminal entry an irregular one. x is to the right of the face center
  seen from outside the face and y is above the bottom of the device's
  `RT_RACK_U` slot; the device is centered across the rack and its faces lie in
  the rack's front and rear planes.

A port with all of this has an exact derived point. `RT_CONNECTOR_POSITION_MM`
overrides it, and a slot or offset outside the rack is rejected. The derivation
is rebuilt from the persisted geometry on reopen and never replaces authored
connector positions or route endpoints.

Vendor faceplate numbering (RT-ARCH-813) lets a cut sheet name a port the way
the vendor does (`Ethernet1/49`, `swp49`, `1/5/2`, "port 49") and map it to
one terminal without guessing. A device or panel specification carries
`"faceplate_numbering"`, a list of groups; each group has its own `source`
(`title`, `reference`, `revision`: the document and revision that state the
naming, the same way other facts are sourced) and the `terminals` it names in
faceplate order, then exactly one of:

- a template: `"first": 1` (the vendor's first port number, 0 or 1 as the
  vendor counts; required) and `"label": "Ethernet1/{n}"`, where `{n}` is the
  port number. When a port has several terminals (a breakout, or the two
  ports of a cage), add `"lanes_per_port": 2` and `"lane_first": 0`, and
  write `{lane}` in the template (`"swp{n}s{lane}"`); terminals are taken in
  order, `lanes_per_port` to a port.
- an explicit list: `"labels": ["1/1/1", "1/1/2", "mgmt"]`, one label per
  terminal, for a faceplate a template cannot say. `first`, `lanes_per_port`
  and `lane_first` are not allowed with it.

The terminals of a specification are its configuration, so a group says what
one terminal is called in that configuration: a cage whose model is two 400G
terminals names the two lanes, and the label of the whole 800G port names no
terminal. A terminal outside every group has no label; one is never derived
from a terminal name, a port count or a product family. A template without
`{n}`, a missing `first`, `{lane}` without `lanes_per_port`, a list whose length
differs from its terminals, a duplicate label, a terminal in two groups, an
undeclared terminal, a missing source and a group on a rack or facility are
rejected when the specification is read. The labels are persisted with the
model (`port_faceplate_labels`, `faceplate_labels` in the materialized view),
rebuilt from the specifications on reopen, and checked against the view. A
specification with numbering is outside the checked-refinement path (it fails
closed there). `target ... inspect` of a `fabric_port` returns a
`faceplate_label` property (`known`, or `unknown` without numbering), the
`cable_schedule.csv` and panel face sheets print it, and
`FabricDef::resolve_faceplate_label(device, label)` and
`MaterializedView::resolve_faceplate_label` return the port path whose label is
exactly `label`, or an error that says the label is unknown or the device has
no numbering. Matching is byte-exact: no case folding or trimming.
The shared validator compares fixed/manual assignments with explicit endpoint
coordinates, cable stock, room bounds, blocked segments and obstacle keepout.
Known contradictions reject the candidate. Missing facts and unsupported
fill/load evidence remain `Unassessed`; a required assignment
with that status returns `IncompleteFacts`, not exhaustive infeasibility.
Unassigned source examples remain unassigned, with room inconsistencies reported
without geometry repair. A declared room height must agree with its y extent,
allowing only floating-point arithmetic roundoff. The bounded simple-polygon
validator supports at most 256 vertices; larger polygons are explicitly
unsupported rather than truncated. Derived nonfinite geometry cannot establish
validity. Search preference flags do not erase known physical obstructions.

A cable is never shorter than the straight-line span between its two authored
connector positions (RT-ARCH-123). When both ends of a two-ended cable carry
`RT_CONNECTOR_POSITION_MM` and no route is assigned, a known stock length
below the reach of that span is a hard rejection. Lengths and positions are
exact integer nanometers inside (RT-ARCH-797): the span is computed exactly
from the nanometer coordinates (no floating-point subtraction) and rounded up
to a whole nanometer, so a 40.01 mm stock fails a 40.02 mm span and a 40.03 mm
stock passes. The message prints exact readable units, never rounded. It names the cable and exactly the two position clauses with their source lines,
at compile and on source-free reopen. A stock at or above the span is only a
lower bound: the cable keeps no route assignment and its routing stays
unassessed, so this check never stands in for a route. An unpositioned end or
an unknown stock makes no claim. An assigned route is assessed by the route
validator above against its own length, which is never shorter than the span.
Proof: `crates/fabric-engine/tests/verilog_connector_reach.rs`.

A cable end without `RT_CONNECTOR_POSITION_MM` is bounded by its rack when the
end's device (through its typed Rack ancestor) or panel belongs to a Rack with
both `RT_POSITION_MM` and an envelope (RT-ARCH-754). The end then lies within a
horizontal radius of the footprint diagonal, rounded up to a whole millimeter,
and a vertical radius of the full height around the rack position, whatever the
rack's orientation. The lower bound between two ends subtracts both radii from
the horizontal and the vertical center distances and is computed in integer
millimeters; an exact connector position stays a point. A strand-form cable
assembly is bounded by its farthest pair of mated, located terminals, compared
with the assembly length; a terminal mated to a face that is not an inventory
port is located through its lane ports when they all lie in one rack. An end
whose rack has no position or no envelope, an end on a device outside any
Rack, and an unresolved assembly terminal stay unknown and make no claim. Stock
below the bound is a hard rejection at compile and on reopen, naming the cable
or assembly, each end's rack, position and envelope, and the `RT_POSITION_MM`
and `RT_CONNECTOR_POSITION_MM` clauses behind its ends. Meeting a rack-envelope
bound proves nothing about reach. Proof:
`crates/fabric-engine/tests/verilog_rack_reach.rs`.

Source-free native admission reprojects context, connector coordinates and route
assignments and reruns this same assessment. Its captured pin bindings are
producer consistency evidence, not independently checked HDL refinement. The
partial independent checker rejects physical-context coverage it cannot prove.
