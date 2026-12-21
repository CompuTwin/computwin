# Onboarding script tests

`test_verilog_demos.py` checks how the contributor demo scripts in
`scripts/demo/` route their work. It runs `build-example.sh` and
`viewer-readonly.sh` against the native minimal leaf/spine project with a fake
`cargo` on `PATH` and records the exact arguments, so it needs no toolchain or
build:

```sh
python3 -m unittest discover -s tests/onboarding -p 'test_*.py'
```

It checks routing only. The real HDL journeys run in the Rust suites (for
example `cargo test --locked -p fabric-cli --test integration_5 -- verilog_onboarding::`,
part of `make test-onboarding`), not here.
