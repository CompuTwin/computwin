# memdev-hints

`memdev-hints` is an optional, dependency-free Python 3.11+ runtime companion
for source architecture annotations. It stores intent. It does not load machine
files, bind hardware, allocate on a NUMA node, schedule work or observe memory.
The static editor extractor does not need this package installed and
must never import the project to discover its annotations.

```python
from typing import Annotated
from memdev_hints import PreferMemory, workload

@workload(target="worker", access="sequential", objective="throughput")
def total(samples: Annotated[list[float], PreferMemory("host_memory")]) -> float:
    return sum(samples)
```

`workload` returns the original function or bound Python method. There is no
wrapper: identity, signature, defaults, annotations, sync/async behavior, results
and exceptions remain those of the original callable. For class/static methods,
place `@workload(...)` beneath `@classmethod` or `@staticmethod`.

Supply at least one keyword: `target`, `access` or `objective`. Roles are exact
strings containing a non-whitespace character; they are not stripped or resolved.
Access is `sequential`, `random` or `unspecified`. Objective is `throughput`,
`latency` or `unspecified`. Omitted fields remain omitted; explicit `None`,
unknown keywords, positional decorator arguments, non-string values and invalid
vocabulary are rejected before attachment. Invalid types raise `TypeError`;
invalid string values and empty declarations raise `ValueError`.

`PreferMemory(role)` and `Workload` are frozen metadata values. Their
`to_intent()` methods return immutable maps using the v1 intent field names.
`get_workloads(function)` returns the stored tuple without evaluating annotations
or calling `get_type_hints`. Workload metadata resides in
`function.__memdev_workloads__`. An incompatible pre-existing value is rejected,
not overwritten. Normal Python code can still replace a function attribute;
these values are metadata, not a security boundary.

Stacked decorators preserve all declarations, outermost first. Identical and
conflicting duplicates are both retained. The core/static context merger handles
field-wise coalescing and conflict diagnostics; this helper does not select an
effective value or prevent the function from running. The helper validates the
values Python passes to it. Detecting computed expressions, import aliases or
shadowed names belongs to static extraction.

For a normal development environment with build dependencies available:

```sh
python3 -m venv .venv
.venv/bin/python -m pip install -e python/memdev_hints
.venv/bin/python -m unittest discover -s python/memdev_hints/tests
```

From the repository root, source tests can also run without installation:

```sh
PYTHONPATH=python/memdev_hints/src PYTHONDONTWRITEBYTECODE=1 \
python3 -m unittest discover -s python/memdev_hints/tests
```

Python's normal import machinery may cache bytecode; the module itself performs
no file or network I/O. Test subprocesses disable bytecode writes so their
no-side-effect assertions address helper behavior directly.
