# Observation tool contract

The [`memdev_get_observations` contract candidate](../../contracts/memdev/observations-v1/tool-semantics.md)
defines exact source/run selection, current and historical classification,
complete records grouped by one layout per page, bounded payloads and opaque
cursor ownership. Its normative text, schemas and independent fixtures are pinned
by the observation bundle manifest.

The imported-record portion is verified. OB03 remains in progress because its
observed-binding requirement depends on D07: either retain declared/unverified
placement for the first release by explicit agreement, or define the independent
verifier and its evidence shape. That choice is pending; this candidate is not
the accepted full observation-tool contract.

The production decoder validates tool requests and self-contained responses.
It preserves original observation provenance and keeps collection availability
separate from retained records. Imported runtime-binding assertions remain
unverified. OB06 still owns independent placement verification after D07.

```ts
import { decodeContract } from "@memdev/contracts";
const request = { contract_version: 1, source_uri: "file:///workspace/main.c" };
const response = decodeContract(
  "https://computwin.invalid/contracts/memdev/observations/v1/get-observations.response.schema.json",
  responseJson,
  { request },
);
```

Request context applies to a complete response; configured limits apply to a
complete request or response. Named definitions validate their own invariants
and reject inapplicable context. Decoding does not authenticate server cursor
state or independently capture current editor/build inputs. OB04 must implement
and verify that lifecycle; current-build selection still awaits D09.

The contract gate runs the shared synthetic corpus through the TypeScript decoder
and an independent Python oracle. The tool implementation, actual editor host and
complete C/target-session demonstration retain separate acceptance gates.

The current checkpoint passes 266 contract, observation, binding, view and
code-context tests on each of Node 26.8.1 and 22.19.0. Both decoders agree on 174
observation cases, including 66 new tool cases. Six disposable oracle regressions,
all six package typechecks and generated-contract checks pass. Two real decoder
boundary regressions exposed ignored context on named definitions and a missing
standalone expiry ceiling; both are fixed. Evidence is retained at
`build/delegation/OB03/run-nh81zddl/contract-handoff.json`.
