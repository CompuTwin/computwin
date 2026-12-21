# Native source navigation

Use **CompuTwin: Open Source Reference** from a current detail or relation document. Choose a reference when the native response provides several. The command opens the current file through VS Code, including changed or dirty editor content. Native SHA-256 values identify provenance; they do not authorize or prevent opening a file.

The canonical file must remain inside configured roots (approved D06 policy). Symlink aliases within those roots are supported. Out-of-root files remain unavailable. Native record selectors remain visible; a supplied span is selected only when it maps safely to the current editor text. Otherwise the file opens without an invented location.

There is no source byte ceiling, picker-reference ceiling or pending-navigation admission cap. Closing or invalidating the owning report cancels navigation; deactivation awaits owned outstanding work. The command does not edit or save source files. Coding-context provenance checks are a separate operation.

A local gate audit, not kept in the repository, recorded the current removals and passing unit checks. Actual installed-host qualification passed in a local checkpoint that was not kept either, including the full datacenter source file. When VS Code cannot synchronize large-file text, navigation uses its ordinary file editor without extension range selection.

## Historical verification

Earlier checkpoint descriptions below retain their historical policy and test outcomes. Their hash-match, stale-file rejection and capacity assertions are superseded by the current behavior above.



```sh
npm test -- machine-view
npm run typecheck
npm run contracts:check
COMPUTWIN_NATIVE_FIXTURE_REPO=/private/tmp/memdev-native-uri-e1uikn8m/racktwin \
MEMDEV_MACHINE_DETAILS_TRACE_DIR="$PWD/build/machine-sources/new-native-run" \
node --test tests/integration/machine-view/native-details.test.mjs
python3 scripts/check_design_plan.py
```

Use a new trace directory. At the source-navigation checkpoint, 28 tests joined
the 49 tree/detail tests. The combined editor lane passed **334 tests on Node 26.8.1 and 22.19.0**;
all six typechecks and the generated-contract check pass. The first run exposed
the clean-open invalidation conflict, which is fixed. An invalid controlled
stale-error fixture and an assertion comparing decoded objects' prototypes were
also corrected; their failures remain recorded.

Two new scenarios use actual activation and the source command with real native
MCP children under controlled VS Code APIs. The hand-authored
[expectations](../../tests/integration/machine-view/details.expectations.json)
now include record selectors for the existing pinned fixture. Five scoped
entities navigate to the exact unchanged source and retain one native session.
The fixture provides no source spans, so those runs verify file/record fallback;
UTF-16 selection is covered by controlled tests. A real edit during source
document opening, without a watcher event, returns `STALE_SNAPSHOT` before the
source is shown.

Each final Node run passes **15 native scenarios** with **627 complete frames,
251 tool calls, 2,802,541 wire bytes and 25 reaped children**. Commands, negative
runs, source identities and artifacts are retained in
`build/machine-sources/handoff.json`. Native source/binary/fixture identities,
contract bundles, generated files, dependencies and lockfile are unchanged.

The [relation slice](machine-relations.md) adds current-page evidence navigation
and one preview-tab regression, bringing source-navigation coverage to 29 tests.
Final combined checks pass 367 editor tests and 19 native scenarios per Node
version. M04 remains in progress: external artifact navigation and actual VS Code
host interaction still need acceptance. The installed host's
earlier startup abort was not retried. These protocol-fixture runs have
diagnostic-only authority and unobserved runtime state; production R07, native
main integration, full gates, current diagnostics/AI tools and packaging remain
open.
