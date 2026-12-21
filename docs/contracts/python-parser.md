# Python parser assets and revision sessions

The adapter uses the published `@vscode/tree-sitter-wasm` package pinned at **0.3.1**, including its matched JavaScript runtime and Python WASM grammar. It has no runtime dependency on an installed editor or a Python interpreter. Package integrity is recorded in the npm lockfile; asset hashes in the local receipt are provenance, not source admission checks.

The package is published by the Visual Studio Code team under MIT. Its [upstream repository](https://github.com/microsoft/vscode-tree-sitter-wasm) describes the paired WASM builds. The grammar loads with ABI **15** in actual tests. The bundled grammar metadata reports version `0.0.0`, so this receipt does not invent an independent grammar release/commit. The package version and binary identity identify the selected artifact.

`loadPythonParserAssets` initializes the package runtime once and shares the loaded immutable grammar. Failure is explicit and failed grammar loading can recover. `parsePython` creates a new parser/tree for each exact captured source revision. It returns supported syntax, syntax error or unavailable; this is a syntax capability, not yet annotation extraction. No project imports, annotation evaluation or Python execution occurs.

`PythonSyntaxSession` exposes nodes while live. It maps only owned nodes to half-open UTF-16 spans and disposes the tree/parser explicitly and idempotently. Cancellation before or after initialization publishes no session. Malformed syntax remains a `parse_error`; callers must not use it to publish previous declarations. Full reparse is the current implementation; incremental editing is not advertised.

Actual WASM indices and point columns use UTF-16 code units in this binding. Tests prove this against the existing independently counted Unicode/CRLF source fixture, plus BOM, astral literals, edited and same-text/different-version captures. Raw byte offsets are not assumed from API comments.

The legacy source `maxBytes` option is accepted without imposing a cap or issuing an advisory, following the user's resource policy. Invalid source text, Unicode and coordinates remain errors. Source capture is pure and performs no file reads.

Initial parser checkpoint: 24 adapter tests passed; six exercised the actual parser. Missing/corrupt assets, syntax failure/recovery, cancellation and disposal were covered. A separate clean, project-local, offline package installation also loaded the grammar and parsed a function. This checkpoint did not claim annotation extraction.

Current M3 verification: 45 adapter tests cover the actual parser, supported imports/scopes, literals, diagnostic aliases, source coordinates and edit behavior. Missing, corrupt and unsupported WASM format versions return unavailable. Runtime initialization failure can retry, and missing runtime assets are reported by the explicit parse operation. Actual packaged NumPy/PyTorch editor workflows pass with all three machine profiles.

## Current static extraction

`extractPython` now connects the actual parser to function/method/parameter inventories and supported literal annotations. It supplies the existing `SourceExtraction` contract to the core normalizer. It does not invoke an interpreter, import application modules, execute decorators or evaluate annotations.

Direct and aliased imports of `memdev_hints.workload`, `memdev_hints.PreferMemory`, `typing.Annotated` and `typing_extensions.Annotated` are supported, including imported module aliases. Ordinary functions, async functions, methods and nested functions are inventoried even without hints. Decorator scope spans include the decorated definition; annotation-origin spans identify the exact decorator or metadata call. Parameter spans cover their declaration.

Bindings are conservative: lexical parameters, assignments, definitions, deletion and global/nonlocal declarations can shadow recognized imports. Wildcard/conditional imports and dynamic namespace manipulation do not establish a resolved annotation. Class-local imports may resolve method decorators/annotations; class namespaces are not treated as method-body lexical closures. The subset does not attempt arbitrary Python execution-order inference. An import name rebound anywhere in its lexical region remains unsupported for annotation resolution.

Repeated definitions with one qualified name receive `qualified_name@UTF16_start` identities, so both exact scopes remain distinct and no definition wins silently. Ordinary unique names remain dotted qualified names such as `Class.method` and `outer.inner`. These identities belong to the exact source revision; callers re-request context after edits.

Workload metadata accepts literal keyword target/access/objective values and validates the frozen vocabulary. `Annotated` memory metadata accepts one literal positional role or the `role` keyword. Stacked decorators and multiple memory metadata entries preserve every valid declaration; the core merger determines conflicts. Computed expressions, f-strings, byte strings, duplicate/unknown keywords and unsupported quoted architecture forms produce current `UNRESOLVED_ANNOTATION` diagnostics. Other metadata is not interpreted as architecture intent. Supported strings preserve exact roles and common Python escapes; named Unicode escape lookup and implicit string concatenation remain outside the supported subset.

Syntax failure returns no scopes/declarations and a current `SOURCE_PARSE_ERROR`. Cancellation publishes no extraction. The production editor adapter uses exact supplied source text and preserves disk/editor identity; non-Python sources retain their language-neutral file-binding path. Actual editor-host annotation hover/navigation qualification remains unfinished M3 work.

The current focused evidence includes ten initial extraction cases, a dynamic-namespace case, four production adapter/core normalization cases and the actual static/runtime parity corpus: all 26 literal cases and five duplicate/conflict cases agree. These tests establish extraction and controlled adapter composition, not full M3 acceptance.
