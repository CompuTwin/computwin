# DSF structural source rejection

This is the separate `examples/inspired/meta_dsf.structure.yaml` comparison
fixture. It is intentionally rejected, and is not the runnable DSF intent
example under `examples/designs/meta-dsf-inspired/`.

The original structure has three successive defects: its panel component is 1U
while its slot and panel template are 3U; the compute-to-leaf domains lack an
explicit NIC-to-plane map; and the compute links install optics on only one end.
The native fixture retains explicit height/mapping rejection guards and unknown
switch and cable rates. Loading it does not read or repair the original YAML.

The engine regression applies separate, explicit private corrections: a 3U
panel component, identity mapping of the eight NICs to eight planes, and 400G
switch optics/rates. Those corrections are test configuration, not facts asserted
about the original hardware. That control retains all 32 unused 64-position
panels and compares the complete 256-computer, 48-switch, 44-rack topology.
The same DSF library uses `PATCH_PANEL=0` in the runnable intent example and
`PATCH_PANEL=1` here; neither configuration fabricates links through unused panels.

Run `cargo test -p fabric-engine --features verilog,z3-solver --test integration_6 verilog_meta_dsf_structure::`
and `cargo test -p fabric-cli --test integration_4 verilog_meta_dsf_structure::`. The latter
checks rejection and a source-free persisted private configuration. These focused
checks are not a substitute for final `make test-k8s` qualification.
