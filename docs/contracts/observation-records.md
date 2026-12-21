# C observation record contract

O01 now has an executable envelope and C record contract. The production
TypeScript decoder and an independent Python oracle agree on 108 hand-authored
cases. This enables the C producer and importer to share source/build identity,
layout descriptions and explicitly captured bytes. The subsequent
[ingestion/history slice](observation-store.md) now adds file/stream import and
immutable run selection. A C producer and editor view remain pending.

The authoritative [schemas and fixtures](../../contracts/memdev/observations-v1/README.md)
include [record semantics](../../contracts/memdev/observations-v1/semantics.md).
The namespace is `https://computwin.invalid/contracts/memdev/observations/v1/`.
Existing machine/application bundle bytes and npm dependency pins are unchanged.

## Consumer API

```ts
import { decodeContract } from "@memdev/contracts";

const reference = "https://computwin.invalid/contracts/memdev/observations/v1/envelope.schema.json";
const layout = decodeContract(reference, layoutJson);
const sample = decodeContract(reference, sampleJson, {
  observationLayout: layout,
});
```

Both inputs are complete JSON records supplied by the caller. The second call
requires a C field-byte sample and validates its prior layout before matching
run, adapter, process, source, build, machine and layout identities. Every range
must lie wholly inside the named registered field. Sequence comparisons and
range arithmetic use exact unsigned 64-bit values, including beyond JavaScript's
safe integer range. The caller narrows the generated payload union by `kind`.

Standalone decoding without layout context only validates the record's own
invariants. It cannot establish field membership. A stream importer must locate
the already accepted layout, supply it for samples and enforce run-wide ordering
and immutable identity before publishing records. Default decoding limits are
256 KiB and depth 128 per record; captured bytes have a separate 64 KiB ceiling.
The [core importer](observation-store.md) supplies total buffering, record-count
and storage limits.

Partial field inventories leave unregistered storage unknown. Complete field
coverage permits deriving padding gaps, with the producer responsible for that
coverage assertion. Partial byte samples are viewable; scalar decoding requires
all bytes of that scalar and the actual endianness. This slice does not decode
scalar values or claim that unavailable padding is zero.

A declared binding ID, process ID, virtual address or host label does not prove
hardware placement. Runtime-binding records carry a model fingerprint and a
hashed external evidence reference, but remain producer assertions until an
independent verifier checks that evidence and native entity membership. Import
must not turn a schema-valid assertion into an observed binding automatically.
The decoder never reads any source, evidence or process-memory path in a record.

## Acceptance and evidence

```sh
npm test -- observations
npm test -- contracts
npm test -- bindings
npm run contracts:check
npm run typecheck
PYTHONDONTWRITEBYTECODE=1 ../computwin/target/development-contracts-venv/bin/python scripts/check_observation_contracts.py
PYTHONDONTWRITEBYTECODE=1 ../computwin/target/development-contracts-venv/bin/python -m unittest discover -s scripts/tests -p 'test_observation_contracts.py' -v
python3 scripts/check_design_plan.py
```

Ten observation tests pass on Node 26.8.1 and 22.19.0, including all 108 corpus
cases, exact arithmetic, sample limits, named-definition checks, provenance
matching, strict context boundaries and non-evaluating parsed-value validation.
All 11 existing contract tests still pass on both Node versions, covering the
unchanged 382 machine/application cases. The 82 binding tests and type checks
for all five workspaces pass. Generation verifies 113 exported shapes and 161
positive fixture assignments, including four additional negative API type checks.

The Python oracle checks four schemas and the same 108 cases. Six disposable
bundle regressions reject bad samples, widened schemas, external references,
upstream/local drift and wrong failure layers without rewriting the manifest.
The existing five-schema application oracle also still passes its 136 cases.

The initial observation suite command failed because the lane did not exist;
this was a missing implementation baseline, not a compiling regression.
A later fixture exposed the Python oracle's different `\S` whitespace behavior:
it incorrectly rejected an ECMAScript-valid record-separator identifier. The
oracle now translates that exact schema escape in memory to the ECMAScript
whitespace set. Six shared whitespace/code-point cases cover that mismatch;
the production JavaScript rule and pinned schema bytes were already correct.

Local logs, exit statuses and source hashes are in `build/observations-contract/`.
`oracle-whitespace-red.log` retains the actual failure. The final source inventory
is `handoff.json`, with verification and its digest in `final-audit.json`.
The fixtures use synthetic hashes, compiler labels, targets and process IDs;
they are not compiler output or evidence about the local computer. No native
RackTwin files or C source were modified in this slice.

## Remaining O01 work

The [subsequent store slice](observation-store.md) implements the bounded UTF-8
JSON Lines reader, immutable run/layout indexes and source/build/machine
classification. Producer hardware assertions remain unverified pending a trusted
evidence path. The [C01 slice](c-layout.md) now provides actual C layout records,
independent compiler probes and production import checks. The [C02 capture slice](c-capture.md)
adds actual initialized field bytes and sanitizer evidence. The
[runner slice](c-demo-runner.md) adds explicit execution, declared bindings and
build-change history checks. Live target-session binding resolution and the editor/AI flow
remain C02/O03/G04 work. NumPy payloads
remain with the optional NumPy adapter; this decoder rejects their unknown kind.
O01 and M4 are not complete.
