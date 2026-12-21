# Inert Python metadata helpers

The P02 runtime slice supplies the local
[`memdev-hints` package](../../python/memdev_hints/README.md), with
`workload`, `PreferMemory`, immutable `Workload` records and `get_workloads`.
It requires Python 3.11+ and has no runtime dependencies. Its build backend is
pinned to setuptools 84.0.0.

## Runtime behavior

`workload` validates a nonempty subset of `target`, `access` and `objective`,
attaches one immutable record to `__memdev_workloads__`, and returns the original
Python function or bound Python method. It adds no call wrapper. Sync/async
functions, generators, signatures, defaults, annotations, results and exception
objects retain their original behavior. For class and static methods, place
the workload decorator below the descriptor decorator.

`PreferMemory(role)` is an immutable value suitable for
[`typing.Annotated`](https://docs.python.org/3/library/typing.html#typing.Annotated).
The metadata values use frozen, slotted
[dataclasses](https://docs.python.org/3/library/dataclasses.html); their
`to_intent()` maps are also immutable. There is no import of NumPy or CompuTwin,
file discovery, hardware lookup, scheduling or memory observation. Ordinary
Python code can replace a function attribute; metadata is not a security boundary.

Roles remain exact strings. The validator follows the frozen Identifier
schema's ECMAScript `\S` rule, including its difference from Python whitespace
classification. It preserves surrounding characters instead of stripping names.
Access and objective use the existing fixed vocabulary. Missing arguments remain
omitted; an explicit `None` is invalid decorator input. Invalid types raise
`TypeError`, invalid string values or empty workload declarations raise
`ValueError`, and existing incompatible namespaced metadata is never overwritten.

Stacked decorators retain every declaration, outermost first. Both identical
duplicates and conflicting valid hints remain present. The core/static merger
coalesces identical fields and diagnoses conflicts; runtime helpers never choose
an effective winner or stop the decorated function because two valid hints
disagree. Invalid argument validation happens before attachment.

The helper receives values Python has already evaluated. Static rejection of
computed expressions, wildcard imports and shadowed names is P01 work. Neither
this helper nor its inspection API evaluates annotations or calls `get_type_hints`.
The future editor extractor must not import a project to discover its intent.

## Verification

From the repository root, with Python 3.11+:

```sh
PYTHONPATH=python/memdev_hints/src PYTHONDONTWRITEBYTECODE=1 \
python3 -m unittest discover -s python/memdev_hints/tests -v
npm run build:core
node --test python/memdev_hints/tests/parity.test.mjs
python3 scripts/check_design_plan.py
git diff --check
```

All **18 runtime tests** pass on Python **3.11.16**, **3.12.14** and **3.14.7**.
They check original callable identity and behavior, immutable values, exact
vocabulary and omissions, method descriptors, duplicate preservation, atomic
failures and unevaluated annotation expressions. A subprocess audit allows
ordinary module reads but rejects file writes, non-module reads, networking,
process creation and scheduling changes. Deliberate write and socket controls
prove that the audit rejects those effects. Tests disable Python bytecode writes;
normal interpreter caching is separate from helper module behavior.

Three Node parity tests pass with Python 3.11 and 3.14. They compare actual helper
output against **26 hand-authored literal-value cases**, validate successful v1
intent payloads, and pass **five duplicate/conflict cases** through the production
core merger. Synthetic declaration locations in that test are explicitly test
fixtures; they are not claimed as results from a static Python parser.

The first subprocess test attempt used a relative `PYTHONPATH` with a temporary
working directory and could not import the package. Making inherited source
paths absolute fixed the harness. This was not a helper behavior regression.

## Local package evidence

An editable install was verified in `build/hints-build-venv` using Python 3.11
and the locally installed setuptools 84.0.0. That build environment exposes
system packages solely to use the available backend offline. Its import identity
and editable `direct_url.json` point to the authored source package.

The generated wheel is
`build/python-hints/dist/memdev_hints-0.1.0-py3-none-any.whl` (4,809 bytes), with
SHA-256 `6b15a9aeb6186752314cac7c51c9701562a6f021f1dd6338f3e1d341a7d0b7d0`.
It contains the exact checked module, `py.typed`, and package metadata. Its
`RECORD` hashes were verified and its metadata has no `Requires-Dist` entries.

The wheel was installed without dependencies or an index into
`build/hints-runtime-venv`, a fresh Python 3.14 environment with system packages
disabled. All 18 runtime and three parity tests pass against that installed
wheel. The import path, sole site-packages directory and installation digest
were verified independently, so source-path fallback does not explain those passes.

To reproduce the offline build when this backend is already available:

```sh
python3.11 -m venv --system-site-packages build/hints-build-venv
build/hints-build-venv/bin/python -m pip install \
  --no-index --no-deps --no-build-isolation --no-cache-dir -e python/memdev_hints
build/hints-build-venv/bin/python -m pip wheel \
  --no-index --no-deps --no-build-isolation --no-cache-dir \
  --wheel-dir build/python-hints/dist python/memdev_hints
python3.14 -m venv build/hints-runtime-venv
build/hints-runtime-venv/bin/python -m pip install --no-index --no-deps \
  build/python-hints/dist/memdev_hints-0.1.0-py3-none-any.whl
build/hints-runtime-venv/bin/python -B -I -m unittest discover \
  -s python/memdev_hints/tests -v
MEMDEV_HINTS_PYTHON="$PWD/build/hints-runtime-venv/bin/python" \
MEMDEV_HINTS_INSTALLED=1 node --test python/memdev_hints/tests/parity.test.mjs
```

Wheel hashes identify this build, not a claimed timestamp-independent rebuild.
Command logs, source hashes, package identity, archive audit and test outcomes
are retained in `build/python-hints/`. No global package installation, npm
dependency change, native-code change or publication was performed.

P02 remains in progress until these shared metadata cases are checked against
the actual P01 static extractor. The full annotated editor/assistant workflow
and G03 acceptance also remain pending. Runtime/schema/core parity does not
substitute for static extraction or an editor-host test.

## Actual static parity continuation

The real WASM-backed extractor now agrees with the controlled runtime helper and independent expected intent across the 26 literal cases and five duplicate/conflict cases. Run `node --test python/memdev_hints/tests/parity.test.mjs python/memdev_hints/tests/static-parity.test.mjs` after building the Python adapter. Computed/unsupported static forms remain diagnostics rather than Python evaluation. Full M3 acceptance includes actual editor hover/navigation and a fresh offline wheel installation with all 18 runtime tests passing. Earlier pending statements above are historical.
