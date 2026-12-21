# M3 Python architecture intent

The runnable foundation now connects static Python intent to the existing
language-neutral context, native machine profiles and editor navigation.
Milestone acceptance is recorded separately in the verification receipt.

| Responsibility | Implementation |
|---|---|
| Services | VS Code tool/hover/command entry points; example CLI argument parsing |
| Processes | `CodeContexts` gathers current scope context; `CodeNavigation` methods coordinate context and navigation; `extractPython` captures, parses, inventories and extracts; example executors plan, run and reduce |
| Controllers | Parser operations, lexical scope resolution, literal decorator/metadata extraction, role resolution and placement derivation |
| Models | Exact source captures and spans, passive intent/contracts, reference index and workload partitions |
| Storage | Explicit source capture, parser asset loading, typed CLI target queries and JSON capture files |

Composition remains in `extension.ts` and the example CLI entry points.
Modules may contain more than one responsibility; entry adapters invoke their
processes, which invoke cohesive operations and passive models. Parser/core
code imports no VS Code behavior. Shared source and intent contracts are data,
not callbacks into editor orchestration. Constructors for metadata and source
models do not perform hidden I/O.

Source invalidation is a passive event. Editor consumers enter their own
operations from subscriptions; the source publisher does not depend on those
consumers executing. Edits/profile/workspace changes clear obsolete context.
Repeated consumers of one failed parse revision receive its verified failure
without repeatedly emitting that transition and cancelling one another.
Reentrant replacement and meaningful consumer-failure behavior remain tested.

| Use case | Status | Remaining limitation |
|---|---|---|
| Literal Python intent extraction | Operational | Documented conservative subset; dynamic/quoted expressions are explicitly unresolved |
| Inert optional runtime hints | Operational | Metadata only; no placement or scheduler behavior |
| Code context and profile rebinding | Operational | Requires a selected/resolved machine; missing roles remain unresolved |
| Hover, go-to-hardware and reverse references | Operational | Reverse references cover open Python documents |
| NumPy, PyTorch and ordinary compute examples | Operational | Local execution; target placement is unfinished |
| NUMA/NVL72/datacenter definition comparison | Operational | Datacenter work plan covers its first rack |
| Actual target placement and performance | Unfinished | Requires separate execution and observations |
| C11/Clang layout and initialized-byte observations | Next milestone M4 | Not accepted by M3 |
| NumPy observations / Rust runtime adapter | Deferred | Not required for M3 |

Resource ceilings/advisories remain retired under the user's policy. No source
hash admission, global installation, remote runner or new enforcement was
introduced. Saved evidence retains source/snapshot identifiers for provenance.

See the [annotated example](../examples/python-intent/annotated_compute.py) and
[parser subset](contracts/python-parser.md).
