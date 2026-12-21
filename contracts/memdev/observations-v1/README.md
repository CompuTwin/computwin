# C records and observation tool contract

This bundle defines the common envelope, C integer-struct layouts, explicit
field-byte samples and the bounded `memdev_get_observations` tool contract.
The examples in `fixtures/cases.json` are hand-authored synthetic records, not
compiler measurements or observations of this computer.

The independent `fixtures/tool-cases.json` corpus adds complete pages, history,
unavailable collection, strict filters and provenance/page failures. The
[tool contract](tool-semantics.md) specifies selection,
single-layout pages, limits and cursor ownership. Wire validation does not itself
implement the tool, authenticate cursor state or prove editor freshness.

[Semantics](semantics.md) defines numeric representation, provenance matching,
range validation and the limits of record validation. Native entity references
reuse the development contract in `../../development/v1`. References resolve
locally, without schema retrieval from the network.

```sh
PYTHONDONTWRITEBYTECODE=1 build/contracts-venv/bin/python scripts/check_observation_contracts.py
npm test -- observations
npm test -- contracts
npm run contracts:check
npm run typecheck
```

The Python oracle requires the same pinned dependencies as the existing
[application contract checker](../v1/README.md). After intentional contract edits,
run it with `--update-manifest`, then run `npm run contracts:generate`. The oracle
checks every fixture and its expected failure layer before changing the bundle
manifest. The TypeScript production decoder checks the same corpus.

The bounded JSON Lines reader, run/history store, scalar decoder, evidence
verification, actual C producer and editor/AI presentation remain separate work.
NumPy records are deferred with the optional NumPy adapter; unknown payload kinds
and any version other than 1 are rejected.
