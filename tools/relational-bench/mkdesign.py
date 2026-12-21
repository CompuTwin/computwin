"""Copy a design directory and override only population parameters (RT-ARCH-815).

    python3 -B mkdesign.py SRC_DIR DEST_DIR HALLS=1 FLOORS=1 ROWS_PER_HALL=16 RACKS_PER_ROW=16

Same method as the reduced tests in crates/fabric-engine/tests/verilog_hyperscale_project.rs:
the fixture files are copied unchanged and only `parameters` in design.json is set (plus
resource_budgets when the manifest declares none). Manifest
paths that leave the directory (examples/designs reference ../../../libraries) are rewritten as
relative paths from the copy back into the source tree (the manifest rejects absolute paths).
"""
import json
import os
import shutil
import sys


def main():
    src, dest, *params = sys.argv[1:]
    src, dest = os.path.abspath(src), os.path.abspath(dest)
    os.makedirs(dest, exist_ok=True)
    with open(os.path.join(src, "design.json")) as f:
        manifest = json.load(f)
    for name in os.listdir(src):
        path = os.path.join(src, name)
        if os.path.isfile(path) and name != "design.json":
            shutil.copy(path, os.path.join(dest, name))
    for field in ("sources", "specifications", "constraints"):
        manifest[field] = [
            item if os.path.exists(os.path.join(dest, item)) else os.path.relpath(os.path.join(src, item), dest)
            for item in manifest.get(field, [])
        ]
    values = {k: int(v) for k, v in (p.split("=") for p in params)}
    # BUDGET_SCALE=N is not a design parameter: it multiplies the resource budgets below, because
    # the budgets were authored for one hall and elaboration time, output and instance count grow
    # with the population (two full halls fit the default 1,000,000-instance limit, four do not).
    scale = values.pop("BUDGET_SCALE", 1)
    manifest["parameters"] = values
    # Resource budgets are the environment, not the design: the default elaboration watchdog
    # (300 s) expires on one full hall, so use the budgets the 200MW example and the one-hall
    # structure fixture already declare. Population parameters are untouched.
    budgets = {
        "elaboration_seconds": 1800, "elaboration_output_bytes": 2147483648,
        "constraint_seconds": 600, "constraint_commands": 5000000,
        "constraint_memory_bytes": 4294967296, "constraint_output_bytes": 8388608,
        "resolution_seconds": 7200}
    manifest.setdefault("resource_budgets", {k: v * scale for k, v in budgets.items()})
    with open(os.path.join(dest, "design.json"), "w") as f:
        json.dump(manifest, f)


if __name__ == "__main__":
    main()
