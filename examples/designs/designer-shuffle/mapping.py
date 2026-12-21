"""Editable OFFLINE designer example; the engine never executes this file.

Generate/check with:
  python3 scripts/generate_shuffle_parts.py --code examples/designs/designer-shuffle/mapping.py
  python3 scripts/generate_shuffle_parts.py --code examples/designs/designer-shuffle/mapping.py --check

The equivalent explicit JSON input is mapping.json (omit --code). A changed
manufactured pattern requires a new part revision/id there before regenerating.
These are configured parts, not a vendor claim. Panel mapping permutes complete
LC links. Harness mapping permutes the four known MPO8 active pairs onto LC
branches, preserving each pair's (0,1) order; it does not specify Tx/Rx polarity.
"""


def mappings():
    # Cycle the first three channels; leave the fourth harness channel fixed.
    cycle = [(index + 1) % 3 for index in range(3)]
    return {"panel": cycle, "harness": cycle + [3]}
