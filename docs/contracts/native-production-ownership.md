# Production native ownership contract

> **Retired / Historical Note:** `crates/fabric-mcp`, `packages/mcp-client`, and
> `computwin-mcp` were removed in commit `e621fbffa` in favor of `computwin target session`
> (see `docs/agent-cli-guide.md`). This document is retained as a historical record linked
> from `racktwin-development-v1.md` and the `2026-10-05` planning artifacts (`RT-ARCH-999`).

## Current milestone scope (user revision)

The user revised delivery priority: M1 remains the working production MCP milestone.
Detailed temporary-allocation, shared-initialization and whole-operation peak
guarantees below are deferred to H1 after M2-M4; they are not accepted or advertised
as satisfied in M1. See the milestone revision (removed 2026-11-22; `git show 49d5f9d0:docs/superpowers/plans/2026-10-09-m1-product-first-revision.json`).
Existing protocol, root restrictions, input/frame/count limits, deadlines, retained
cache controls, cancellation and observed process/scratch cleanup remain in place.
Operation working reservations are declared admission allowances, not proven actual
heap or RSS ceilings. Historical failures remain evidence for H1.


N03 freezes the implementation interfaces for the user's approved D01 decision:
supervised resident workers retain canonical native models between queries.
This is a design acceptance, not a running production server or a memory-limit
claim. Its implementation baseline was N02, whose cumulative bundle is
[native-raw-validation](native-raw-validation.md).

The existing `MachineService` and public v1 schemas stay unchanged. The current
`WorkerPool::run` is a one-request process owner requiring response EOF and child
exit. It cannot serve resident snapshots unchanged. The current `SessionStore`
owns `QueryProjection` in its process; it remains an in-process utility, not the
production server's remote registry. Reuse its limits, clock, cancellation and
observable lifetime rules in the new resident-session adapter.

## Owners and lifetime

One MCP connection has one server session. Each admitted snapshot has one native
worker process and one supervisor. A worker never changes its snapshot or serves
another session. Identical fingerprints do not share workers, handles or cursor
secrets in v1. Re-resolve creates a new handle; it never replays a solver merely
to answer a query. Worker loss invalidates its handle and cursors and requires
an explicit resolve.

```mermaid
flowchart LR
  MCP[MCP adapter] --> S[MachineService and resident session registry]
  S --> P[Resident supervisor pool]
  S --> E[Captured input evidence and release receipts]
  P --> W[One worker per snapshot]
  W --> M[MachineSnapshot and native indices]
  W --> Q[QueryProjection and query pager]
  W --> V[Optional owned validation ledger and pager]
```

| Resource | Sole lifetime owner | Charge and release |
| --- | --- | --- |
| Native intent, catalog, exact `ResolvedIntent`, structure, `FabricDef` or raw view | Worker `ResidentMachine` | Worker Rust allocation meter; drop on worker close, or process death |
| Expanded materialization, runtime-only fabric indices | Same worker; preserve original objects | Same meter; never reconstruct them from Serde or replace them with an empty fabric |
| Captured files, directory memberships, alias bindings, root capabilities and pinned helper map | Worker's `MachineSnapshot` | Allocations counted once by the meter, including duplicate byte copies; close descriptors and drop on teardown |
| Entity/relation indices, adjacency, identity keys | Worker's `QueryProjection` ownership graph | Same meter, including spare capacity and actual collection allocations |
| Query pager and cursor key | Worker's `SnapshotQueries` | Same meter; cursors die with that owner |
| Complete validation rows, page index, digest, authority reason and validation pager | Worker's optional `SnapshotValidation` | Reserve growth before first validation; same meter; retain unchanged until worker teardown |
| Graph, proof objects and temporary validation indices | One worker operation | Working-memory/scratch limits; drop before reporting an idle worker; do not retain GraphIR between calls in this version |
| Generated materialized source artifact | Worker projection while live; supervisor owns its enclosing directory | Charge actual file bytes to cache and scratch budgets; delete after references are invalidated and the process is settled |
| Exact `RTIC0001` captured-input evidence | Parent registry entry as one boxed byte buffer | Charge its allocation; decode temporarily for independent freshness checks; drop on retirement |
| Snapshot IDs, encoded immutable resolve/release receipt, artifact identity, reservation | Parent registry entry | Charge all retained buffers/capacities and entry storage; keep only bounded receipt after cleanup |
| Child handle, process group, pipes, guardian, I/O threads and scratch lease | Resident supervisor, independent of async caller | Bounded supervisor resources; retain ownership through observed termination, reaping, pipe joins and scratch cleanup |
| Pending request/reply buffers, temporary evidence decoder and schema values | Admitted operation | Separate bounded working reservation; release after encoding/publication or settled cancellation |

`ResidentMachine` contains `Arc<QueryProjection>`, `SnapshotQueries`, a validation
pager and `Option<SnapshotValidation>`. Shared Arcs do not duplicate native facts.
Its construction uses `resolve_machine`, `EntityIndex`, `ConnectionIndex` and
`QueryProjection`; there is no public constructor accepting unverified machine
JSON. The parent retains no `NativeMachine`, `ResolvedIntent`, `FabricDef` or
`QueryProjection` clone.

The parent's input-transfer buffer proves captured inputs, not a native model or
checked authority. It is decoded once per snapshot, at resolve, using
independently supplied launch roots, capture/transfer limits and a fresh
cancellation token; the decoded capture is cached, bound to the snapshot's exact
verified digest, and later tool calls reuse it rather than decoding again
(the retired server tested this in `capture_decoded_once_per_snapshot`). The session canonicalizes the launch roots and pins each
root directory's identity (device and inode) once, at launch; workers receive
the canonical paths, and a capture whose roots name other directories is
denied (`ROOT_DENIED`, new resolves) or stale (`STALE_SNAPSHOT`, rechecks of
earlier snapshots), even when their content is the same. The comparison covers
the whole root list: a root that now resolves to another root collapses the set
and is rejected too. Known limit: the worker re-opens the roots by path and the
capture transfer does not carry the identities of the directories it read, so
the identity check runs on the parent's own decode of the transfer, not on the
worker's reads. A root swapped away and back while the worker reads cannot be
detected by identity; the parent's decode still requires every captured path,
binding and byte to match the pinned roots at that time, so such a swap can
only yield content identical to the pinned root's. Carrying the worker's root
identities would be a new input-transfer version. Verify the generated artifact independently through its
owned directory and recorded identity/hash. Each admitted entry caches its
decoded capture once (RT-ARCH-149) and charges it from its structure
(`InputCapture::retained_heap_bytes`): file contents with their `Arc` counters,
paths, digests, URIs, directory members, the cancellation token and a bound
for each B-tree's nodes. A cached capture also holds an open directory handle
for each trusted root until the entry settles.

## Admission and accounting

Public `active_workers` counts executing native commands and their unsettled
cleanup, not idle resident children. `queue_size` bounds additional accepted
commands. At most one command executes per snapshot, and a per-snapshot wait
counts against that same global queue. Acquire snapshot availability and an active
slot together: a request waiting for a busy snapshot must not occupy an active
slot needed by another snapshot. Deadlines include both waits and pipe writes.
Schedule the oldest runnable request, preserving order within each worker.

`max_cached_snapshots` includes active and retiring admitted snapshots until
cleanup finishes. An additional resolve can use a staging slot, bounded by
`active_workers`. Thus the total live worker ceiling is
`max_cached_snapshots + active_workers`, including staged/retiring children.
Guardians add at most one process per worker. This explicit resident-process
ceiling is an additive capability; it does not silently reinterpret the public
active-command limit as a total-process limit.

The cache ledger uses this charge, with checked arithmetic throughout:

```text
entry_charge = worker_rust_requested_bytes
             + worker_external_retained_bytes
             + parent_retained_bytes
             + retained_artifact_bytes
cache_charge = registry_storage + sum(admitted_or_retiring_entry_charge)
             + reserved_retained_growth
             + metadata_only_receipt_charge
```

The worker binary installs a `GlobalAlloc` wrapper around `System`. Its
nonallocating atomic counters count successful Rust allocation layouts,
deallocations and reallocations across all threads. Count the entire live worker
Rust heap, including runtime baseline and library caches; do not subtract an
estimated baseline or infer usage from serialized JSON. This naturally includes
map nodes, Vec/String spare capacity, Arc allocation headers and shared backing
storage once. Failed allocations must not increase live bytes. Counter overflow
or inconsistent accounting sets a nonallocating failure flag; the safe caller
rejects the result and retires the owner. Allocator callbacks never panic or
unwind, allocate diagnostics, or recurse through the global allocator.

Sample at a documented quiescent boundary after dropping operation temporaries.
Conservatively charge the entire live sample, including any outgoing buffer still
present; do not subtract encoded buffer lengths. Rust permits allocation elision
and coalescing, so source-level allocations do not necessarily correspond to
separate underlying blocks. Counters must not justify unsafe assumptions about
program behavior. See the [GlobalAlloc contract](https://doc.rust-lang.org/std/alloc/trait.GlobalAlloc.html).
Transport buffers retained across commands remain charged. The child
entry point is synchronous; no background Rust work may grow retained state while
idle. If a dependency requires such work later, its growth must be reserved before
this contract can be extended.

The current retained model roots are Rust-owned records, collections and helper
bytes. Native solver/graph/proof objects must be destroyed before the sample.
N13 must audit these roots, including private resolved-intent fields and
runtime-only fabric indices, and record any externally allocated retained data.
Unknown external storage is not zero: reject publication until its reservation
rule exists. Memory-mapped retained files would require an explicit mapped-byte
charge; the current design retains no graph mappings after validation.

Parent cache entries use exact boxed evidence/receipt buffers and a bounded
registry with counted allocation capacities. Count identifiers, artifact paths,
entry storage and read/retirement bookkeeping as well as byte content. Avoid
retaining generic decoded JSON or captures whose complete allocation charge has
not been supplied. Supervisor stacks, OS pipe buffers, allocator bookkeeping,
shared libraries and temporary native execution are separate process overhead;
their count/buffer bounds must be exposed in the implementation receipt.

This is complete accounting of the specified retained representations, not a
complete RSS measurement or peak-memory guarantee. C/C++ runtime caches,
allocator fragmentation and transient solver allocations are not measured by
the Rust counter. Reuse the existing optional Linux `RLIMIT_AS` ceiling as an
address-space bound, with actual enforcement tests under N10. macOS must report
that ceiling unavailable and reject a launch requesting it. No RSS guarantee is
advertised on either platform.

Initial resolution is staging work: reserve a bounded frame/evidence allowance,
one staging child and up to `max_cache_bytes` of retained-candidate capacity
before starting. Staging has a separate, explicit working budget, not an invisible
cache entry. A too-large candidate is killed and cleaned up without evicting live
snapshots. Peak native execution still depends on the supported OS ceiling.

Before each call, reserve its bounded I/O/decoder work and any allowed retained
growth. The first validation reserves the configured complete report ceiling
plus accounted retained overhead; ordinary pages cannot create a second report.
The worker receives an absolute retained-byte grant and must return its measured
post-operation usage within that grant on success or domain error. The parent
shrinks the reservation only after validating the reply. Unexpected growth,
missing usage, or inability to restore a legal charge retires the worker; it
never leaves uncharged cached data. Failure to obtain a grant before dispatch
leaves the existing snapshot usable.

Graph scratch is not covered by the finding-store byte limit. Add a worker-only
working-scratch bound and preflight actual lowering cardinalities/file capacities
before constructing `GraphBuilder`. Enforce generated-artifact limits while
writing. The default aggregate scratch ceiling per staging/active operation is
1 GiB, configurable at trusted launch. Retained evidence also counts against the
512 MiB default cache budget. Check count/byte overflow before allocation or
file creation; do not infer a peak-memory bound from graph/entity counts.

## Private protocol and exported boundaries

The retired server used the private `worker_protocol`, `worker_memory`,
`resident` and `resident_sessions` modules behind `MachineService`. The existing one-shot worker
API remains usable for its existing callers/tests; resident production work uses
the new owner. Share existing platform cleanup and parent-guard primitives,
without weakening their tested termination/reaping rules.

The private resident frame is distinct from the one-shot `RTWK0001` protocol:

```text
8 bytes  ASCII RTRW0001 (the launch identity carries protocol_version 1)
8 bytes  nonzero monotonically increasing exchange ID, unsigned big-endian
8 bytes  complete payload length, unsigned big-endian
payload:
  4 bytes metadata length + strict UTF-8 JSON metadata
  8 bytes domain JSON length + exact domain JSON bytes
  8 bytes captured-input length + exact RTIC0001 bytes
```

Each response echoes the outstanding exchange ID. Only one exchange is in flight
per worker. Metadata is capped at 64 KiB; domain JSON at the configured complete
public payload limit; the entire private payload at the configured worker output
limit (128 MiB by default). Transfer bytes also obey `TransferLimits`. These
limits apply together, including prefixes. Check declared lengths before
allocating. Empty attachments are required where the message table forbids them.
Metadata rejects duplicate/unknown fields and invalid tags/counts. Domain bytes
are validated using the corresponding existing v1 request/response contract;
do not round numeric tokens or discard duplicate keys before validation.

The following types are the implementation boundary. New structs/enums use
closed typed fields; no unconstrained metadata map substitutes for them.

| Export | Required fields or signature |
| --- | --- |
| `WorkerIdentity` | protocol version, actual engine/build identity, public contract digest, accounting scheme `rust_global_layout_v1` |
| `WorkerLaunch` | absolute Unix root/path bytes, native stdlib location, capture/transfer/index/projection/query/validation limits, scratch ceiling; all supplied by trusted parent launch configuration |
| `SnapshotSeed` | fresh server session ID and unused snapshot ID; native fingerprint is computed by the child |
| `RetainedGrant` | `max_bytes`: absolute maximum post-operation Rust requested plus external retained bytes; positive and within the parent's existing reservation; artifact bytes have a separate bound and cache charge |
| `ResidentUsage` | Rust requested bytes, external retained bytes, retained artifact bytes, accounting-valid flag; distinct from the old pool's active/queued counts |
| `ArtifactReceipt` | owned relative path, file identity, exact byte length and SHA-256; raw materialized input has no generated artifact |
| `ResidentCommand` | `Open`, `Publish`, `Call`, `Close`, with the payload rules below |
| `ResidentReply` | `Opened`, `Published`, `Completed`, `Stopped`, `Rejected`, or `Failed`; typed usage where a model remains resident |
| `NativeOperation` | entity list, dependencies, inspect, connections, validation; maps one-to-one to existing generated request types |
| `ResidentPool` | `open(seed, launch, resolve, cancel)`, `call(resident, operation, grant, cancel)`, `retire(resident)`, `close()`, `usage()`; async handles do not own child lifetimes |
| `ResidentKey` | opaque pool-issued routing identity, not a PID or a process/data owner; a registry-issued active lease must authorize each call |
| `Retirement` | awaitable supervisor completion; dropping the waiter does not stop cleanup or free reservations |
| `ResidentSessionStore` | stage/commit resolve, begin/finalize read lease, release, expire, acknowledge settled retirement, usage and close; full handle comparison at both read boundaries |

`worker_memory` exports `TrackedSystem`, `HeapSample` and a checked sample API.
Only product binaries install `#[global_allocator]`; libraries do not install an
allocator into embedding applications. Worker startup verifies that tracking is
installed before accepting a model. `ResidentKey` copies do not extend lifetime
or reserve another copy of native data; the supervisor and registry remain the
owners and reject retired keys. The parent supplies fixed executable and
argument arrays; tool requests cannot select a command, environment, roots or
worker mode. Paths in trusted private metadata retain Unix bytes; public file
URIs keep the existing exact file-URI behavior.

| Exchange | Allowed state and attachments | Result and next state |
| --- | --- | --- |
| `Open { identity, launch, seed, grant }` | First frame only; domain is `RtResolveRequest`; no transfer attachment | Arm guardian before reading, verify launch/build, run canonical resolution and build indices/projection; `Opened` carries an actual successful resolve response, input transfer, artifact receipt and usage; remain staged |
| `Publish { snapshot, grant }` | Staged only; no attachments; exact returned fingerprint and seeded IDs | Recheck native freshness and grant; `Published` confirms bound identity/usage; parent may perform final freshness/admission checks and publish the external handle |
| `Call { operation, grant }` | Published only; domain is the matching existing request, including full handle; no transfer | Execute through existing native facade, perform freshness checks and return `Completed` with exact domain reply and post-operation usage; remain resident |
| `Close` | Idle staged or published worker; no attachments | Drop native state, return `Stopped`, then exit; parent still observes exit, reaps and cleans before freeing charge |

Metadata is a closed JSON object tagged by `kind` with these exact spellings.
The following lists give every top-level key apart from `kind`; absent optional
objects use explicit `null`, not omitted fields. No metadata key stores a second
copy of the domain response or captured-input attachment.

| `kind` | Other metadata keys | Attachments |
| --- | --- | --- |
| `open` | `identity`, `launch`, `seed`, `grant` | Resolve request; no capture |
| `publish` | `snapshot`, `grant` | Both empty |
| `call` | `operation`, `grant` | Matching request; no capture |
| `close` | None | Both empty |
| `opened` | `identity`, `usage`, `artifact` | Successful resolve response and nonempty input capture; artifact may be null |
| `published` | `snapshot`, `usage` | Both empty |
| `completed` | `operation`, `usage` | Matching success or domain-error response; no capture |
| `stopped` | None | Both empty; process must exit |
| `rejected` | None | Resolve domain-error response; no capture; process must exit |
| `failed` | `code`, `message` | Both empty; process must exit |

`snapshot` is the existing complete public handle. `operation` is one of
`list_entities`, `list_dependencies`, `inspect`, `connections`, `validate`, mapped
respectively to the existing `RtListComponents`, `RtListDependencies`, `RtInspect`,
`RtConnections`, `RtValidate` request/response types. `RetainedGrant` has the
single integer field `max_bytes`. Private byte counts use checked `u64` integers;
path bytes use arrays of integers in `0..=255`, converted without lossy Unicode.
Reject unrepresentable lengths before converting to the host allocation size.
Each nested record is likewise typed and rejects unknown/duplicate keys.

`rejected` is legal only in response to `open` or `publish`. It preserves the
original resolve error (including late freshness/admission failures), drops all
staged native state and ends the child. It never publishes a handle. The parent
holds staging reservations until actual settlement even though this terminal
reply carries no live usage. `failed` is a terminal internal failure with a
UTF-8 message of at most 1,024 bytes and a closed code: `incompatible_identity`,
`invalid_launch`, `invalid_protocol`, `accounting_failed`, or `internal`.
It is allowed for an outstanding exchange only, maps to the appropriate parent
failure, and cannot assert checked authority or usable resident state. If framing
does not establish an exchange ID, exit without inventing a reply ID.

`Opened`/`Publish` do not mean the parent has exposed the handle. Unpublished
workers can be closed without ever minting a usable external reference. Resolve
still reports decode/identities passed, full report not run and diagnostic-only
authority, exactly as the current resolve schema requires. Actual checked
authority can come only from `SnapshotValidation`'s native proof path.

Unexpected EOF, wrong exchange ID, unsolicited/duplicate frame, message in the
wrong state, extra attachment or invalid domain result retires that worker and
publishes no partial result. A valid native domain error may keep the worker only
when its state, freshness and usage remain legal. Process exit after a reply but
before final publication invalidates that response. No ordinary resident reply
waits for EOF; EOF is required only when settling a closed process.

Stderr is separate from framed stdout and MCP stdout. Limit it per exchange and
while idle; idle output cannot accumulate without a cap. Overflow kills the
worker. Supervisors continue to detect exit, hangup and stderr overflow while
workers are idle; they do not require a later query to notice loss.

## Publication, retirement and races

Use these parent entry states: `Staging`, `Committing`, `Active`, `Retiring`,
`Receipt`, then removed. `Retiring` records the reason, cancellation scopes,
outstanding leases and supervisor completion. It is never readable and remains
charged even if all callers have abandoned their futures.

1. Reserve staging/operation capacity and unused IDs. Spawn and bind the owned
   child, never a caller-provided process. Validate `Opened`, input capture,
   artifact ownership and measured usage. Complete `Publish` while still staged.
2. Recheck inputs/artifact and plan cache admission under the registry lock.
   Failed preflight/grant/admission does not evict active handles. Successful
   admission may select only unleased LRU entries; receipts are evicted first.
3. Commit the selected retirements and candidate identity atomically. Keep the
   candidate staged/committing and inaccessible while victim charges remain.
   Reap and clean victims before transferring the candidate into the cache budget
   and exposing its handle. Do not subtract a victim on a sent kill signal.
4. Recheck cancellation, source freshness and owned worker liveness before the
   final reply. After the commit point, failure can discard the candidate and
   retain committed evictions; never claim a rollback resurrected an old worker.
   A source edit or cancellation after commit can therefore fail resolve, while
   a failed admission before commit leaves existing live handles intact.
5. A query acquires a read lease for all three handle fields, then the shared
   queue/operation grant. Recheck ownership immediately before dispatch and
   after native/parent freshness checks before publication. A concurrent release,
   close, stale observation or worker loss defeats late success. Dispatch and
   delivery check ownership, liveness and the artifact's O(1) identity (path,
   file identity, length, mode and times). One full input and artifact content
   pass runs after native completion, under the read's own cancellation, before
   publication. A cancelled or timed-out pass on a read that never completed
   proves nothing about the source and keeps the queued-cancellation rule.

Release invalidates the handle immediately, cancels its queued/running requests,
and awaits process settlement before returning `released`. Repeated release joins
the same retirement and then returns `already_released` from the bounded receipt.
Releasing stale input does not require fresh source files. Wrong-session, evicted
or expired receipts return `SNAPSHOT_EXPIRED`. Idle expiry uses the injected
monotonic clock; active/queued leases prevent idle expiry, and completion updates
activity. A regressed clock never authorizes further work.

Queued cancellation affects only that request, starts no process/command and
leaves a resident snapshot usable. Cancellation, timeout or abandonment after
dispatch retires the whole owning worker: native execution is not reliably
interruptible in-process. Other queued calls for that handle fail expired; other
snapshots remain usable. The initiating call returns `CANCELLED` or `TIMEOUT`
only after termination/reaping/cleanup. Once the worker's `Completed` reply has
been acknowledged and its usage committed, native execution is over: a later
cancellation, timeout or abandonment discards the response and keeps the worker
published. Before that point it still retires the owning worker. Parent-to-child cancellation is owned by
the supervisor; a JSON cancel message cannot interrupt a blocked solver.

A successful resolve that the MCP adapter does not deliver (the request was
cancelled, the connection closed, or the result became an error reply such as
`RESULT_TOO_LARGE`) is released through the ordinary release operation before
the call completes, so its worker does not stay admitted until session close.
A residual window remains after the adapter's handler returns: rmcp drops a
reply whose cancel it processes after the handler returned, and a reply can
cross a client's `notifications/cancelled` on the wire (the client then
ignores it). Such a delivered-but-unseen snapshot stays until it is released
or the session closes; under `report_only` nothing evicts it earlier.

Native size/admission failures map to `RESOURCE_LIMIT`; an unrepresentable public
row/page maps to `RESULT_TOO_LARGE`; malformed child protocol/unexpected exit maps
to `RESOLUTION_FAILED`; known stale input/artifact observations retain
`STALE_SNAPSHOT` evidence. Existing decode/root/input error distinctions survive.
An invalid validation verdict is still a successful domain response. No worker
error is promoted to a diagnostic pass or checked proof.

MCP EOF/disconnect and service close reject new work, invalidate handles, cancel
queued work, stop all resident/staged workers, reap leaders, join I/O, remove
owned scratch and finally release reservations. Supervisor threads must survive
async executor shutdown. Releasing an active slot before this sequence completes
is forbidden. Cleanup failure remains charged/quarantined and is reported; it is
not successful release or recovered capacity. It is reported as a
`resident_cleanup_quarantined` diagnostic on the original resolve or read
error (code, message and worker diagnostics unchanged), never instead of it.

The session's settlement owner polls every in-flight retirement each round,
so one slow cleanup does not delay another owner's release. Settlement is
fail-closed: if the owner panics, the session closes, every unsettled owner
is marked quarantined (its charges kept) and waiting releases and `close()`
return an error instead of waiting. `close()` waits a bounded time (30 s) and
then returns `CloseTimedOut` naming the retiring and quarantined owners it
left; the pool's guardian keeps reaping those workers.

## Hard death and scratch recovery

Reuse `arm_worker_parent_guard` before native work. Its independent guardian
keeps working when only the worker is suspended and kills the owned group when
the server's stdin writer disappears. The supervisor retains that writer until
cleanup. Worker/descendants must retain their process group and credentials;
this is trusted-native lifecycle containment, not an arbitrary-code sandbox.
After server hard death, tests observe terminal descendants; orphan reaping is
the OS's responsibility, not a claimed wait by a dead parent.

Each server launch creates an owner-only instance directory under a dedicated local
configured scratch root. Each worker gets an owner-only child directory. Record
a versioned owner marker and hold an exclusive OS file lock for the instance;
inherit its open lock descriptor into workers and guardians so a live orphan
still prevents recovery. PID files and age alone are never deletion authority.
Never explicitly unlock an inherited descriptor while another owner remains:
duplicates share one lock. Keep descriptors open across the controlled exec and
close them only at final settlement. This follows the documented
[Linux flock lifetime](https://man7.org/linux/man-pages/man2/flock.2.html) and
[Darwin duplicate-lock behavior](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/flock.2.html).
Locking remains cooperative; remote-filesystem semantics require separate support.

At startup, recovery visits only marked direct children of that dedicated root.
Require matching owner/mode, recognized marker version and a successfully acquired
nonblocking exclusive lease. Skip locked/live instances. Open paths relative to
the owned directory without following symlinks; unlink links themselves, never
their targets. Unknown/unmarked entries are untouched. Bound traversal and bytes;
report locked, malformed or failed recovery separately. Do not widen cleanup to
arbitrary temporary directories or source roots. If required locking or safe
directory operations are unsupported, fail that launch capability explicitly.

Normal cleanup removes files only after the owning worker is settled and no
publication lease can return their references. Close the scratch lease last.
After a hard kill, the guardian terminates processes; the next permitted launch
recovers only unlocked owned remnants. There is no claim that SIGKILL executes
Rust destructors or immediately removes temporary files.

## Implementation packets and verification

N03 adds four prerequisite packets so the worker entry point does not also have
to invent framing, accounting, safe scratch recovery and resident supervision.

| Packet | Bounded result | Dependency and primary files |
| --- | --- | --- |
| N12 | Strict resident frame/message codec | N03; `worker_protocol.rs`, codec regressions |
| N13 | Rust allocation meter, usage arithmetic and retained-root audit | N03; `worker_memory.rs`, independent allocation fixture/tests |
| N14 | Owned scratch leases and bounded crash recovery | N03; `resident_scratch.rs`, filesystem/process regressions |
| N15 | Resident supervisor and command admission | N12, N13, N14; `resident.rs`, process helper, independent process tests |
| N04 | Product native worker entry and canonical retained model | N15; `worker_entry.rs`, `bin/racktwin-native-worker.rs`, real worker tests |
| N05 | Parent remote registry, complete cache charges, resolve/release | N04; `resident_sessions.rs`, `machine_service.rs`, lifecycle tests |
| N06 | All native query/validation operations and error mappings | N01, N02, N05; service/worker operation dispatch, scratch preflight and query tests |
| N07 | End-to-end cancellation, hard-death and recovery assertions | N06; real service/worker lifecycle tests |
| N08 | Product stdio executable and literal launch configuration | N07; existing planned executable/launch files |

The dispatch register specifies exact owned files and command availability.
Shared crate exports/manifests remain coordinator-owned. None of these packets
may replace real worker entry with a fixture server or import test service code
into production. N04 may reject the query operations reserved for N06 explicitly;
N08/T01 acceptance requires all eight public service operations to be real.

Implementation acceptance must cover these cases independently of happy paths:

| ID | Required observation | Owner |
| --- | --- | --- |
| P01 | Byte-exact frames; malformed lengths, truncations, duplicate keys, foreign IDs and extra attachments rejected before publication | N12 |
| P02 | Multiple exchanges work without EOF; no command allowed before open/publish or after close | N12, N15 |
| A01 | Vec capacity, map nodes, shared Arc storage, realloc success/failure and freed allocations counted correctly; counter overflow fails closed | N13 |
| A02 | Retained native roots audited; unknown external storage rejected; no encoded-size proxy for omitted runtime indices | N13, N04 |
| A03 | Exact quota boundary, one byte over, growth rejection and failed admission preserve all expected reservations/handles | N05, N06 |
| L01 | Wrong session/fingerprint, stale evidence, expired receipts and replayed cursors cannot access another resident owner | N05, N06 |
| L02 | Queued cancellation preserves a snapshot; active cancellation, suspended worker and deadline kill/reap before freeing capacity; cancellation after a committed reply only discards it | N15, N07 |
| L03 | Release/EOF races reject late replies; abandoned waiters and executor shutdown do not abandon cleanup | N05, N07 |
| L04 | Failed admission does not evict; committed LRU retirement remains charged until reaped; final source changes invalidate publication | N05 |
| L05 | Hard server death terminates worker/descendants; live lease prevents recovery; unlocked owned remnants recover; symlink targets/unmarked directories survive | N14, N15, N07 |
| V01 | Real checked, structure-only and raw fixtures retain their existing authority, totals, references and paged results | N04, N06 |
| V02 | Real product stdio round trip, all eight tools, child cleanup and independent synthetic oracles | N08, T01 |

N03 evidence uses an executable lifecycle model and an isolated allocation probe,
plus design/dispatch audits and unchanged-native hashes. These test the proposed
rules and accounting mechanism, not the future product implementation. Each
packet still needs a compiling baseline regression, focused tests and its
appropriate composition gate. Linux containment, main-tree integration, full
native validation and real editor-host gates remain outstanding.
