#!/usr/bin/env bash
# Costed BOM and procurement artifacts
#
# Demonstrates generating a priced bill of materials from a fabric design,
# showing the shortest path from "interesting design tool" to "useful
# procurement output."
#
# Topology:
#   16 servers (2x 100G NICs, Mpo12) across 4 racks
#   8 leaf switches (4 per plane, 48-port), 4 spine switches (2 per plane, 64-port)
#
# Expected outputs:
#   - artifacts/bom.csv: Aggregated bill of materials
#   - artifacts/costed_bom.csv: Identity-aware BOM; rows without authored
#     part identity remain unpriced
#   - artifacts/cable_schedule.csv: Construction projection v1 (endpoints,
#     connector, strands, length, medium, end labels, rack/U)
#   - artifacts/cable_labels.csv: Short labels for every cable end and
#     assembly terminal, with rack location
#   - artifacts/panels/: Diagnostic per-panel face-sheet projections
#   - artifacts/computwin-artifact-set.v1.json: Manifest binding every file's
#     exact bytes to the design receipt and the price-list bytes

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
CLI="${COMPUTWIN_BIN:-computwin}"
ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
DESIGN="$ROOT/examples/designs/procurement-fabric/design.v"
OUTDIR="$(mktemp -d /tmp/fabric-costed-bom-demo.XXXXXX)"
mkdir -p "$OUTDIR/artifacts"

echo "=== Step 2: Build fabric graph ==="
"$CLI" build "$DESIGN" -o "$OUTDIR/procurement.graph"
echo ""

echo "=== Step 3: Create workspace (save design) ==="
"$CLI" design "$DESIGN" -w "$OUTDIR/ws-procurement"
echo ""

echo "=== Step 4: Generate standard artifacts (BOM, cable schedule, labels, panels) ==="
"$CLI" render-artifacts -w "$OUTDIR/ws-procurement" -o "$OUTDIR/artifacts"
echo ""

echo "=== Step 5: Bill of materials (uncosted) ==="
echo "  Aggregated BOM from the fabric design:"
echo "  ---"
cat "$OUTDIR/artifacts/bom.csv"
echo "  ---"
echo ""

echo "=== Step 6: Generate costed BOM with price list ==="
echo "  Applying sample_prices.json under the exact-identity policy"
echo "  Resolution: explicit unit_price > exact authored part identity > unresolved"
echo "  Descriptions, tags, category, connector type, and length never select a price"
# One output directory holds one manifest-bound artifact set, so render the
# complete set again with the price list bound into its manifest.
"$CLI" artifacts --all -w "$OUTDIR/ws-procurement" --price-list "$SCRIPT_DIR/sample_prices.json" -o "$OUTDIR/artifacts"
"$CLI" verify-artifacts "$OUTDIR/artifacts" --price-list "$SCRIPT_DIR/sample_prices.json"
echo ""

echo "=== Step 7: Costed BOM output ==="
echo "  This design authors no part identities, so every row must remain unpriced:"
echo "  ---"
cat "$OUTDIR/artifacts/costed_bom.csv"
echo "  ---"
echo ""

# Count rows by the price_status column (computwin.costed-bom.v1): item rows
# are priced or unpriced; summary rows are grand_total, priced_subtotal or
# unpriced_lines.
read -r LINE_ITEMS UNPRICED_ITEMS TOTAL_ROWS UNPRICED_MARKER < <(python3 -I - \
  "$OUTDIR/artifacts/costed_bom.csv" <<'PY'
import csv
import sys

with open(sys.argv[1], newline="") as stream:
    rows = list(csv.DictReader(stream))
items = [row for row in rows if row["price_status"] in ("priced", "unpriced")]
unpriced = [row for row in items if row["price_status"] == "unpriced"]
totals = [row for row in rows if row["price_status"] in ("grand_total", "priced_subtotal")]
marker = [row["quantity"] for row in rows if row["price_status"] == "unpriced_lines"]
print(len(items), len(unpriced), len(totals), marker[0] if len(marker) == 1 else -1)
PY
)
if [[ "$LINE_ITEMS" -eq 0 ]]; then
  echo "ERROR: costed BOM contains no line items" >&2
  exit 1
fi
if [[ "$UNPRICED_ITEMS" -ne "$LINE_ITEMS" || "$TOTAL_ROWS" -ne 0 ]]; then
  echo "ERROR: a BOM row was priced without an authored part identity" >&2
  exit 1
fi
if [[ "$UNPRICED_MARKER" -ne "$LINE_ITEMS" ]]; then
  echo "ERROR: costed BOM does not mark its unpriced lines" >&2
  exit 1
fi

echo "=== Step 8: Cable labels (first 20 lines) ==="
echo "  One short label per cable end and assembly terminal, with its rack location:"
echo "  ---"
head -20 "$OUTDIR/artifacts/cable_labels.csv"
echo "  ---"
echo ""

echo "=== Summary ==="
echo "  Total line items: $LINE_ITEMS"
echo "  Unpriced items:   $UNPRICED_ITEMS (expected: source authors no part identities)"
echo "  Grand total:      none (costed_bom.csv has an unpriced_lines row instead)"
echo ""
echo "  Artifacts written to: $OUTDIR/artifacts/"
echo "  Workspace at:         $OUTDIR/ws-procurement/"
