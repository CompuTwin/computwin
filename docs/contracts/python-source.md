# Python source capture and coordinates

This document preserves the initial capture slice below. Current parser and extraction implementation is described in [Python parser assets and static extraction](python-parser.md).

The first P01 slice adds `@memdev/python-adapter` with a source capture and
coordinate API. It supplies the exact text identity and offsets needed by the
planned static extractor. It does not parse Python, resolve annotation names,
return declarations or claim a supported extraction state.

## Captured source

```ts
import { capturePythonSource } from "@memdev/python-adapter";

const captured = capturePythonSource({
  uri: "file:///project/pipeline.py",
  text: editorText,
  buffer_origin: "editor",
  document_version: 7,
});
const span = captured.span(parserStart, parserEnd, "utf16_code_units");
```

The caller chooses the coordinate unit explicitly after verifying its parser
API. The [Tree-sitter web binding](https://github.com/tree-sitter/tree-sitter/blob/master/lib/binding_web/README.md)
uses a separate runtime and language WASM; their eventual pinned integration
must prove the coordinate conventions against actual parser output.

The returned snapshot retains exact text and a validated v1 `Document`: supplied
URI, SHA-256 of the text's UTF-8 representation, UTF-16 length, `python` language,
buffer origin and document version. Disk captures require a null version; editor
captures require a nonnegative safe integer. Equal text can have different
document versions even when its hash is unchanged.

Capture performs no file reads. Disk callers must supply text decoded losslessly
from UTF-8 and preserve a BOM if present; other disk encodings need an explicit
host policy before this hash can identify their saved bytes. Editor snapshots
identify the passed buffer text. There is no newline or Unicode normalization.
Unpaired surrogates fail explicitly because UTF-8 replacement would collapse
different source values into one hash. A new edit produces a new snapshot;
previous text, identity and coordinates remain unchanged.

The legacy `maxBytes` option no longer imposes resource admission caps or advisories, following the current user policy.
Coordinate tables are private to the snapshot; the public object, document,
returned points and spans are immutable.

## Coordinate behavior

The API supports explicit `utf8_bytes` and `utf16_code_units`:

- `toUtf16(offset, unit)` converts a source offset to the contract's unit.
- `toUtf8(utf16Offset)` converts a UTF-16 code-point boundary to a byte offset.
- `span(start, end, unit)` returns a half-open UTF-16 span.
- `offsetAt({row, column}, unit)` returns a UTF-16 offset from a zero-based point.
- `pointAt(utf16Offset, unit)` returns the corresponding zero-based point.

Byte offsets inside an encoded code point and byte conversions from the middle
of a surrogate pair fail. UTF-16 positions themselves may address the middle of
a pair, matching the editor unit. Combining marks retain separate code-point
boundaries; visual grapheme width is not substituted for source length.

Only LF advances the row. CR remains a column, including the CR before LF in
CRLF. A point may address the LF position at the end of a row; the following
offset belongs to the next row. A trailing LF creates a final empty row.
Offsets outside the exact revision, invalid units, fractional values and reversed
spans fail instead of clamping. Empty spans are valid for EOF diagnostics; symbol
and parameter scope validation separately requires nonempty spans.

## Verification and limits of this slice

```sh
npm test -- python-adapter
npm run typecheck
npm run contracts:check
npm test -- bindings
npm test -- contracts
python3 scripts/check_design_plan.py
git diff --check
```

All **18 source tests** pass on Node **26.8.1** and **22.19.0**. The CRLF fixture
contains an astral character, a combining mark and accented text. Its offset
table was counted independently; Python `hashlib` computed the expected hash
from fixture bytes without executing the Python source file. Tests also cover
BOM, NUL, lone CR, Unicode line separators, empty/unterminated lines, invalid
boundaries, document identity, limits and immutable edits. Four negative
TypeScript usages check immutable revisions, explicit units, disk versions and
the absence of extraction results.

A fresh offline installation of all five workspaces passes the source suite,
whole-workspace typecheck and generated-contract check. The main workspace's
82 binding tests and 11 contract decoder tests still pass. The lockfile changes
only the root workspace list and new local adapter entries; no external dependency
version changes. Contract regeneration updates generator-input metadata while
leaving all generated shapes and embedded schemas identical.

Evidence and source hashes are retained in `build/python-source/`. The clean
installation is `/private/tmp/memdev-python-source-52rfy65x/clean`.

Production parser integration is pending. The npm registry probe failed with
DNS resolution error, and an offline probe found no usable cached
`web-tree-sitter` package. Installed VS Code runtime/grammar candidates were
inspected read-only; the preference between upstream package availability and
vendoring those artifacts remains unanswered. No installed binary was added to
the repository, and this slice introduces no parser runtime dependency.

P01 remains in progress: pin and load the actual grammar/runtime, verify parser
positions, resolve supported imports and shadowing, extract literal metadata,
produce diagnostics and current scope inventories, and test edits plus hostile
imports without executing application code. These source tests do not establish
those behaviors or complete the annotated Python milestone.

## Current parser continuation

The published matched runtime/grammar is now installed project-locally. See [Python parser assets and sessions](python-parser.md) for current evidence. The earlier dependency probe failure above is historical; actual static annotation extraction remains in progress.
