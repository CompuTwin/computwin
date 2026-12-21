# Routing harness contract

RT-ARCH-796. Written down from the code as built, 2026-11-21. CompuTwin is the harness for routing: the model says
what must be true (the **job**), a router produces a **result**, and CompuTwin **checks** the result against the
model. Routers plug in behind one trait, `fabric_route::Router` (`crates/fabric-route/src/router.rs`). Two
implement it: `Freerouting` (an external process, board copper) and `PathwayRouter`
(`crates/fabric-engine/src/pathway_router.rs`, CompuTwin's own pathway router for cables and fibers). Both run
through the same loop, `run_harness` (`crates/fabric-route/src/harness.rs`), which writes the same result and check
formats.

Every format below is fixed at v1: one format per file type, and a reader rejects any other string
(`shape_errors_are_reported` in `contract.rs`).

| File | Format string | Constant |
| --- | --- | --- |
| Job | `computwin.route-job.v1` | `JOB_FORMAT` |
| Result | `computwin.route-result.v1` | `RESULT_FORMAT` |
| Check | `computwin.route-check.v1` | `CHECK_FORMAT` |
| Harness report | `computwin.route-harness.v1` | `HARNESS_FORMAT` |
| Pathway session (native router only) | `computwin.pathway-session.v1` | `SESSION_FORMAT` in `pathway_router.rs` |

Lengths are exact integer nanometers (`Nm`, `units.rs`). In JSON a length is readable text with a unit, such as
`"40.01 mm"`; reading accepts `nm`, `um`, `mm`, `cm`, `m`, `mil` and `inch` and rejects a value finer than one
nanometer (tests `lengths_are_readable_text_with_units_and_exact`, `sub_nanometer_values_are_rejected_not_rounded`).
Every record below rejects unknown fields (`deny_unknown_fields`; test `unknown_job_fields_are_rejected`).

## Job: what must be true (`RouteJob`, `contract.rs`)

| Field | Unit and meaning |
| --- | --- |
| `format` | The job format string above. |
| `board` (`FileIdentity`) | `path` and `sha256` of the file given to the router: the Specctra DSN for Freerouting, the model snapshot for the pathway router. The harness refuses to run when the file's digest differs from `sha256`, and checks it again before every attempt (`run_harness`). |
| `links[]` (`LinkObligation`) | One entry per obligation. |
| `links[].id` | The link's name in reports. Unique in the job. |
| `links[].nets` | The board nets (copper) or cable ids (pathway router) that realize the link; at least one; each must be routed. |
| `links[].length_budget` | Optional. `max`: longest allowed routed length of each net of the link, in nanometers. `enforcement`: `check` (default, the harness checks the result) or `router` (the router must honor it while routing). |
| `links[].matched_group` | Optional name of a matched group. Must be declared in `matched_groups`. |
| `links[].pathway_limits[]` | Optional. Any of `fill_ratio`, `segment_load`, `bundle_load`: the router must keep the route within each pathway's declared limit. Always router-enforced: the harness has no check for them. |
| `matched_groups[]` (`MatchedGroup`) | `id`; `max_skew`, the largest allowed difference between the routed lengths of the member links' nets, in nanometers; `enforcement` as for a budget. |

`RouteJob::validate_shape` rejects a wrong format string, a repeated link id, a link with no nets, a repeated group
id and a link that names an undeclared group (`shape_errors_are_reported`). `validate_nets` rejects a net the router's
board does not have (`Router::board_nets`). `computwin route job` writes a job for a board's nets.

## Capabilities: what a router can enforce (`RouterCapabilities`)

| Field | Meaning |
| --- | --- |
| `router` | The router's name. |
| `connect_nets` | Can connect nets. A router without it is rejected for every job. |
| `length_budget` | Can enforce a length budget while routing. |
| `matched_length` | Can enforce a matched-length skew while routing. |
| `pathway_fill_ratio`, `pathway_segment_load`, `pathway_bundle_load` | Can keep a route within that pathway limit. |

Declared today: Freerouting connects nets and nothing else (`Freerouting::capabilities`). The pathway router also
connects nets and nothing else: its search does not see a budget, and nothing in CompuTwin computes capacity (the model
has no pathway cross-section and no cable weight inside the lowered model; RT-ARCH-965).

**A job with an obligation the router cannot honor is rejected before the router runs, and every such obligation is
named** (`RouteJob::validate_for_router`; tests `unsupported_router_obligations_are_rejected_by_name`,
`check_enforcement_is_accepted_by_any_router`, and for the pathway router
`a_job_with_an_obligation_the_router_cannot_enforce_is_rejected_before_it_runs`,
`a_job_asking_for_capacity_limits_is_rejected_before_it_runs_naming_each`). Messages:

- `router '<r>' cannot connect nets`
- `link '<id>' asks router '<r>' to enforce a length budget of <max>, which it cannot; use enforcement "check"`
- `matched group '<id>' asks router '<r>' to enforce a skew of <skew>, which it cannot; use enforcement "check"`
- `link '<id>' asks router '<r>' to keep its route within the pathway <fill ratio|segment load|bundle load> limit, which it cannot`

Nothing is silently dropped: an obligation with enforcement `check` is accepted by every router because the harness
checks it afterwards.

## The router interface (`Router`)

| Method | Meaning |
| --- | --- |
| `capabilities()` | The record above. |
| `board_nets(board)` | The names of the nets or cables the board offers, so a job naming an unknown one is rejected before the run. |
| `route(board, session_out, settings)` | Route `board`, writing the router's session to `session_out`. A run that fails or times out still returns its provenance; only a router that cannot start returns an error. |
| `read_result(board, board_sha256, session)` | Read the session into a `RouteResult` on the board whose digest is `board_sha256`. |

`RouterSettings` (`router.rs`) are router settings only: effort, passes, seed. A setting key is a dotted lowercase
name; a key beginning `gui.` or `-`, an empty value and a value with whitespace are rejected
(`settings_reject_design_and_harness_keys`). The pathway router has no settings and rejects any.

## Result: what the router produced (`RouteResult`)

| Field | Meaning |
| --- | --- |
| `format` | The result format string. |
| `board_sha256` | Digest of the file the result was routed on. The check compares it with the job's. |
| `nets[]` (`NetRoute`) | One record per net or cable. |
| `nets[].net` | Net name or cable id. |
| `nets[].connectivity` | `connected`; `open` (with `islands`, the groups of pins or connector ends not joined, and `missing`, the number of joins still needed: islands minus one); `no_connection_needed` (fewer than two pins); `plane_unproven` (copper joins the pins only if a plane's fill does, and the conservative fill model leaves islands; `connectivity.rs`, `plane_fill.rs`). |
| `nets[].routed_length` | Nanometers. Copper: the whole copper tree of the net, each segment rounded up to the next nanometer then summed, via barrels excluded (`NetRoute` comment; test `segment_length_rounds_up_only_when_inexact`). Pathway: the exact route length. |
| `nets[].segments`, `vias` | Copper: layer, endpoints and width of each track piece; via padstack, position and layers. Empty for a pathway route. |
| `nets[].pathway_segments` | Pathway: the ordered, directed segment identities of the cable's route. Omitted from the JSON when empty, so a copper result keeps its bytes (`a_copper_result_serializes_without_the_pathway_fields`). |
| `nets[].uses_plane` | Whether a plane on this net was counted as copper. |
| `unsupported[]` | Copper items or nets that could not be represented exactly. |
| `unrouted[]` (`Unrouted`) | Nets the router declined to route: `net` and `reason`. Omitted from the JSON when empty. The pathway router adds one per cable with no valid route, and the net's `connectivity` is `open` with the cable's two connector ends as its islands (tests `a_cable_with_no_admissible_pathway_is_in_the_unrouted_list_with_its_reason`, `a_cable_whose_shortest_route_exceeds_the_policy_maximum_is_unrouted_with_its_reason`). |
| `rules` (`RuleReport`) | Copper only: narrowest track, nets with tracks narrower than their rule width, closest spacing, spacings below the rule, and what could not be measured. Reported beside the links; it never changes a link's status. Empty for a pathway result. |
| `provenance` | The record below, bound by the harness. |

A plane is never counted as copper unless proven: an unproven plane is `plane_unproven`, which the check reports as
unassessed.

## Provenance: what produced the result (`Provenance`)

| Field | Meaning |
| --- | --- |
| `router`, `router_version` | Name; version when known (Freerouting: read from its log, `version_is_read_from_the_log`). |
| `router_executable` | `FileIdentity` (path, SHA-256) of the router's jar or binary. `null` for the pathway router: it runs in-process. |
| `java`, `java_version` | Identity of the Java runtime of an external Java router; `null` otherwise. |
| `settings` | The settings of the attempt. The pathway router records `policy`, the route policy id it was configured with. |
| `input` | `FileIdentity` of the board file or model snapshot the router read. |
| `output` | `FileIdentity` of the session file the router wrote, when it wrote one. |
| `started_unix_ms`, `finished_unix_ms` | Wall clock, milliseconds. |
| `exit_code`, `timed_out` | The process exit code, or `timed_out` when it was stopped at the timeout. |

The pathway router's identity is its name `computwin-pathway`, `router_version` equal to the version of the
`fabric-engine` package, and the digest of the snapshot it read (test
`the_pathway_router_is_a_router_and_the_harness_passes_its_shortest_route`). This follows how the Yosys and Tcl runtime
identities are recorded.

## Check: the result against the model (`check`, `ModelCheck`)

`check(job, result)` gives each link `passed`, `failed` or `unassessed` and the findings behind it. A link takes its
worst finding; a link with none passes. `ModelCheck` carries `format`, `job_board_sha256`, `result_board_sha256`,
`links[]` (`link`, `status`, `findings[]`), `summary` (`passed`, `failed`, `unassessed`) and `rules`.

The reasons a check can give are the four variants of `Finding` and nothing else:

| Finding | Status | When |
| --- | --- | --- |
| `open` (`net`, `islands`) | failed | The net's connectivity is `open` (`open_net_fails_and_blocks_skew`). A cable in the unrouted list is open. |
| `over_budget` (`net`, `routed`, `budget`) | failed | A connected net's routed length exceeds the link's budget by one nanometer or more (`budget_is_exact_at_the_nanometer`). |
| `skew_exceeded` (`group`, `skew`, `max_skew`, `longest_net`, `shortest_net`) | failed | The routed lengths of a matched group's members differ by more than `max_skew` (`skew_beyond_limit_fails_every_member`). This is the "mismatched pair" reason. |
| `unassessed` (`reason`) | unassessed | The check could not decide: the result was routed on another board than the job names (a stale binding); a net is absent from the result; a net has fewer than two pins; a plane's fill is unproven; a skew's members are not all connected (`missing_net_and_wrong_board_are_unassessed_never_passed`; CLI test `a_board_changed_after_the_job_is_unassessed_never_passed`). |

**Nothing missing is ever reported as passed.** A stale or missing binding is `unassessed`, never `passed`. An empty
set of links does not pass (`ModelCheck::all_passed`).

Not checked today: that two links do not share a pathway or tray (plane diversity and shared risk,
RT-ARCH-742), and that a pathway's fill, load or bundle limit holds (capacity, RT-ARCH-965). The ticket's first design
sketch named both as reasons; the code has neither. A job cannot ask for either to be checked: capacity limits can
only be asked of the router, which today declares it cannot honor them.

## The loop (`run_harness`)

1. Reject an empty attempts list, invalid settings, a board whose digest differs from the job's, a job the router
   cannot honor (`validate_for_router`) and a job naming a net the board lacks (`validate_nets`). Nothing has run.
2. For each attempt in order: verify the board's digest again (a changed board stops the run with an error); run the
   router; compare the router's own record of the bytes it read (`provenance.input.sha256`) with the job's digest; read
   the session (`read_result`); bind the provenance; `check`. Stop at the first attempt whose links all pass. A reader
   reads the board once and parses only bytes whose digest it has just checked, so a result never rests on other bytes
   than the digest it names; a difference at any of the three points stops the run with the same "changed during the
   run" error, never an attempt's error. The limit: Freerouting hashes its input before the jar starts, so a rewrite
   and a rewrite back inside one external run cannot be seen without giving the router a private copy of the board.
3. When no attempt passes, report every attempt with its findings and the links that did not pass in the last checked
   attempt. A run that produced no checkable result lists every link. The reason text is
   `routing did not pass within the design after <n> attempt(s); the design is unchanged`.

Tests: `retries_with_router_settings_until_a_pass_and_keeps_every_attempt`, `stops_and_reports_when_no_attempt_passes`.
The report is `HarnessReport` (`format`, `board_sha256`, `attempts[]`, `outcome`); each attempt keeps its settings,
provenance, result, check and an error text when it produced no checkable result.

## What a router must and must not do

A router **must**:

- declare its capabilities truthfully; the harness rejects a job before the run on that declaration alone;
- route only on the file it is given and write its session where it is told;
- return its provenance for every run it started, including a failed or timed-out one;
- report a net it did not route as open, and the pathway router also lists it in `unrouted` with a reason.

A router **must not**:

- change the design. The harness changes router settings only; layer count, board outline, placement, pathway
  capacity and connector choice are design decisions. When routing cannot succeed within the design, the harness stops
  and reports why, and a person or agent decides (`a_budget_below_the_shortest_route_fails_the_check_and_the_design_is_unchanged`,
  `a_cable_with_no_admissible_pathway_is_in_the_unrouted_list_with_its_reason`: the board file's bytes are equal after);
- silently drop an obligation: it declares what it cannot do and the job is rejected;
- be bundled, linked or downloaded by CompuTwin (see below).

## The pathway router (`PathwayRouter`)

`PathwayRouter::new(policy_id)` routes the authored cables of a model under one route policy whose objective is
`shortest_valid` (any other objective is an error naming it; `lowest_load` and `prefer_existing` are not implemented).
Its board is the model snapshot (a `FabricDef` as JSON); its nets are the authored cable ids that have exactly two
connector ends. Its search is `fabric_model::fixed_routes::shortest_valid_route`: the exact shortest directed route
over admissible pathway segments, ties to the lexicographically smallest segment sequence. Lowering calls the same
function to select a route and `assess` calls it to re-derive that route on reopen, so there is one search (test
`the_pathway_router_returns_the_route_lowering_selected`). A cable with no admissible route, or whose shortest route is
longer than the policy's `max_length_m`, is unrouted with the reason; the policy maximum is compared the way `assess`
compares it. Capacity limits do not exclude a segment and are not checked.

Its session is `computwin.pathway-session.v1` (`PathwaySession`: `format`, `board_sha256`, `policy`, `cables[]` with
`cable`, `ends` and an `outcome` that is `routed` with `pathway_segments` and `length_nm`, or `unrouted` with a
`reason`).

## External routers: configuration and record

An external router is installed by the user and runs as a separate process. CompuTwin does not bundle, link or
download it (Freerouting is GPL-3.0, CompuTwin is MIT; test `a_missing_router_fails_clearly_and_nothing_is_bundled`).
`computwin route run JOB BOARD --freerouting-jar PATH` (or `COMPUTWIN_FREEROUTING_JAR`) names the jar; `--java`
(`COMPUTWIN_JAVA`), `--java-option`, `--timeout`, `--setting KEY=VALUE` and `--max-passes` complete the configuration.
The configuration is recorded in each attempt's provenance: the jar's path and SHA-256, the Java executable's identity
and version, the settings, and the input and output digests. `computwin route check` runs step 3 alone on a result
produced elsewhere (a board's own wiring, or a router session), with the same check.
