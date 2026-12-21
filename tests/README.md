# Tests

Run the normal local gate from the repository root:

```bash
make test
```

This runs:

- focused Rust crate tests, including the `fabric-engine` GB200 Aria pod tests
  (see [the Aria invariants](../docs/aria-gb200-physical-invariants.md)) and
  `fabric-verify` invariant suites
- all TLA+ specs under `formal/tla` via `make test-tla`
- the native diagnostic gate matrix under `tests/fixtures/native_diag`
  (`make test-diag-native`)

Additional targets:

```bash
make test-tla
make test-rust-full
make test-diag-native
```

`make test-tla` uses a local `tlc` binary when available and otherwise falls
back to Docker with the diag image.
