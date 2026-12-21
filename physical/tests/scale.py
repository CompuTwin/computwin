"""Cluster benchmark: run once per size in a fresh Linux process."""

import json
import resource
import shutil
import statistics
import sys
import tempfile
from pathlib import Path
from time import perf_counter_ns

from test_reference import DESIGNS, ROOT, Snapshot, compile_design

count = int(sys.argv[1])
assert count >= 2
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    source = root / "examples/designs/mesh"
    shutil.copytree(DESIGNS / "mesh", source)
    for shared in ("libraries", "specifications"):
        (root / shared).symlink_to(ROOT.parent / shared)
    manifest = source / "design.json"
    project = json.loads(manifest.read_text())
    project["parameters"] = {"X": count, "Y": 1}
    manifest.write_text(json.dumps(project))
    start = perf_counter_ns()
    saved = compile_design(source / "design.json", Path(tmp) / "design.graph")
    elapsed = perf_counter_ns() - start
    shutil.rmtree(source)
    with Snapshot(saved) as model:
        east = "design/routers[0].router:p[0]"
        peer = "design/routers[1].router:p[1]"
        assert model.inspect(east)["peers"] == [peer]
        assert model.definition("design/routers[0].router") == model.definition(
            f"design/routers[{count - 1}].router"
        )
        steps = [0]

        def step():
            steps[0] += 1
            return 0

        model.db.set_progress_handler(step, 1)
        model.inspect(east)
        model.db.set_progress_handler(None, 0)
        samples = []
        for _ in range(101):
            start = perf_counter_ns()
            model.inspect(east)
            samples.append(perf_counter_ns() - start)
        print(
            json.dumps(
                {
                    "routers": count,
                    "definitions": model.db.execute("select count(*) from definition").fetchone()[
                        0
                    ],
                    "build_ms": elapsed / 1e6,
                    "bytes": saved.stat().st_size,
                    "process_peak_rss_kib": resource.getrusage(resource.RUSAGE_SELF).ru_maxrss,
                    "child_peak_rss_kib": resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss,
                    "inspect_median_us": statistics.median(samples) / 1000,
                    "inspect_sql_steps": steps[0],
                }
            )
        )
