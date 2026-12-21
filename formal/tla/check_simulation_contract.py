#!/usr/bin/env python3
"""Behavioral controls for SimulationTransition.tla (RT-ARCH-054).

Each mutation deletes one conjunct of the independent reproducibility decision
and must produce a counterexample to the named invariant in the positive
configuration. A seed-free decision, a wall-clock policy, untyped identity and
unlabelled aggregates are therefore each independently load-bearing.
"""
import os
from pathlib import Path

from check_allocation_contracts import run

ROOT = Path(__file__).resolve().parent

MUTATIONS = (
    ("accept-unseeded", '    /\\ config.seed # "Unseeded"\n', "ClaimedReproducibleRunsNeedExplicitPolicy"),
    ("accept-wall-clock", '    /\\ config.timing = "FixedStep"\n', "ClaimedReproducibleRunsNeedExplicitPolicy"),
    ("accept-path-identity", "    /\\ TypedEvents(events1) /\\ TypedEvents(events2)\n", "AcceptedEventsAreTyped"),
    ("accept-unlabelled-aggregate", "    /\\ LabelledAggregate(stats1) /\\ LabelledAggregate(stats2)\n",
     "AcceptedAggregatesStateWindowAndDomain"),
)


def main():
    logs = Path(os.environ.get("TLC_META_ROOT", ROOT.parents[1] / "target/tlc-states"))
    logs.mkdir(parents=True, exist_ok=True)
    source = (ROOT / "SimulationTransition.tla").read_text()
    config = (ROOT / "SimulationTransition.cfg").read_text()
    safety = config.partition("PROPERTIES")[0]
    run("SimulationTransition", source, safety, "simulation-baseline", logs)
    failures = []
    for name, clause, invariant in MUTATIONS:
        anchored = "\n" + clause
        if source.count(anchored) != 1:
            raise SystemExit(f"Mutation {name} must apply exactly once (got {source.count(anchored)})")
        try:
            run("SimulationTransition", source.replace(anchored, "\n", 1), safety,
                "simulation-mutation-" + name, logs, invariant)
        except SystemExit as error:
            failures.append(str(error))
    if failures:
        raise SystemExit("\n".join(failures))


if __name__ == "__main__":
    main()
