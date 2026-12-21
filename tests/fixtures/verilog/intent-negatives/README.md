# Intentional native topology failures

These are owned regression projects, not positive release examples. The pinned
[cases registry](cases.json) links each original corpus source and its hash to the
exact native parameters, expected semantic guard and single corrective change.

| Case | Invalid authored requirement | Corrective control |
| --- | --- | --- |
| `duplicate_tier_names` | Both tiers have identity `leaf` | Rename only the second tier to `spine` |
| `impossible_oversub` | Oversubscription numerator −2, denominator 1 | Set only the numerator to 1 |
| `insufficient_spine_ports` | 16 leaves × 24 uplinks require 384 spine faces, but 2 × 8 provide 16 | Set each spine's port capacity to 192 |
| `missing_endpoints` | Endpoint count is zero | Set only endpoint count to 16 |

The common HDL module implements actual endpoint and full leaf/spine wiring.
It computes capacity from the same nonblocking port split as the original source.
Its conditional `rt_error_*` branches follow the existing topology library's
elaboration guard convention. Only the selected invalid branch references an
undefined semantic-error module. Tests require the elaborator's actual `ERROR:
Module ... referenced` diagnostic, not a guard name merely echoed from HDL text.
Changing a label, ratio or capacity boundary therefore exercises the condition.
Numeric parameters are explicitly signed 64-bit values at both module boundaries,
so negative manifest overrides participate in signed comparisons.

Explicit specifications retain 1U computers/switches, 100G configured mode,
one 100G QSFP-DD capacity parent per face and MPO12/12-strand fiber. Electrical lane maps, chip inventory, full dimensions and
world coordinates remain unknown. Positive controls use direct 1m endpoint and
6m fabric cables; they are capacity/endpoint controls and do not claim original
through-panel BOM parity. Each corrected original YAML separately exposes its
missing-panel declaration error, which is retained in the regression.

Run from the repository root with the pinned authoring tools:

```bash
cargo test -p fabric-engine --test integration_7 verilog_intent_negatives::
cargo test -p fabric-cli --test integration_3 verilog_intent_negatives::
cargo run -p fabric-cli -- validate tests/fixtures/verilog/intent-negatives/duplicate_tier_names/design.v --format json
```

The last command intentionally fails with `authoring_error` and `diagnostic_only`
authority; it produces no system model. Corrective controls validate real native
models but do not upgrade source authority.
