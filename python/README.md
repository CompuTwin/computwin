# CompuTwin Python clients

These optional Python 3.11+ packages consume model facts or annotate client code:

- [computwin-topology](computwin_topology/README.md) loads, inspects and exports
  configured system facts. Workload policy belongs to
  [example clients](../examples/workloads/README.md).
- [memdev-hints](memdev_hints/README.md) supplies inert source annotations;
  it does not discover hardware, schedule work or estimate machine capacity.

From the repository root, install both for local development:

```bash
python3 -m venv .venv
. .venv/bin/activate
python -m pip install -e python/computwin_topology -e python/memdev_hints
python -m unittest discover -s python/memdev_hints/tests
python -m unittest discover -s python/computwin_topology/tests
```

Each package owns its `pyproject.toml`; there is no umbrella package or `dev`
extra in this directory. The Rust CLI and viewer do not require either package.
See the [repository layout](../AGENTS.md#layout) before moving
client code or replacing example inputs.
