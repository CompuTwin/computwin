# Full A100 brownfield fixed-rack source

This configured model preserves the original ten compute racks: 40 six-U computer envelopes, 320 declared GPUs, 80 NVSwitch envelopes, eight 64-port leaves, eight 64-port spines, 18 panels and 1,344 installed 200G QSFP56 optics. The eight independent rails retain 40 active leaf downlinks and 21 uplinks per rail (ports 42–62), plus every unused installed optic. The maximum connected-route downlink/uplink ratio is explicitly 2:1.

Source provenance is `examples/customer-evals/gpu-generation-mix/a100_brownfield_fixed_racks.intent.yaml`, SHA256 `f562a64ecf9ef2b71a75d518a1312da18eb33e1af034b19cc874460f65efa786`. `A100-SXM4` is the source accelerator label. GPU memory, CPU inventory, electrical lane mappings, internal NIC identities and GPU-to-NIC attachment remain unknown. The source's 30 kW per compute rack is a configured aggregate consumption fact; individual device power and a rack power budget are not inferred.

The model retains all 1,128 physical Ethernet segments and 2,560 exact GPU-to-NVSwitch logical incidences with 1.5 m physical intent. Logical NVLink incidence does not manufacture connectors, cable parts, ASIC counts or electrical lane counts from the legacy illustrative copper segments. Transparent passive panels retain unknown electronic rate limits. Physical rack coordinates, top-down source elevations converted to bottom-up U, and generic authored switch part strings remain explicit.

The original validates/builds diagnostically but lacks a checked resolved-design certificate for its eight-plane configuration. Native qualification is still in progress; no vendor hardware certification or final public-gate completion is claimed.

The old expander also emits generic panel dimensions and device-center XYZ from rack U and default geometry. These are not authored product dimensions. Native inventory retains the exact rack XYZ and source-derived physical U map; component geometry remains unknown rather than presenting those defaults as measured hardware facts. Original template names are source provenance, while typed native hierarchy and ownership supply runtime identity.

Validate with `computwin validate examples/designs/a100-brownfield-fixed-racks/design.v`. Build with `computwin build examples/designs/a100-brownfield-fixed-racks/design.v -o /tmp/a100-brownfield.graph`; inspect that saved graph independently of the authoring inputs.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `examples/designs/a100-brownfield-fixed-racks/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/a100-brownfield-fixed-racks/design.json` passes.
