#!/usr/bin/env python3
"""Engine-to-spec refinement check for SimulationTransition.tla (RT-ARCH-054).

Two Rust engines emit concrete run traces (`computwin.sim-refinement-trace/v1`):
the chaos engine (`fabric_chaos::run`, failure events on persisted cables) and
the packet engine (`fabric_sim::run`, per-placement window observations keyed
by persisted placement identities: the typed Rack, else the owning device). Each trace records
the declared run policy, two executions of that policy (first run and replay),
the window aggregate each execution stated, and the verdict of the Rust
reproducibility decision. This driver maps each concrete trace onto the
abstract state space of SimulationTransition.tla with an abstraction function
that is independent of the engine, and asks TLC to check that the resulting
five-state behaviour satisfies the spec's `Init`, every step satisfies the
spec's `Next` (Configure, ExecuteFirst, ExecuteReplay, Accept/Reject), and
every state satisfies the positive configuration's invariants.

A trace that the spec cannot produce fails the check. A Rust change that
accepts an unseeded, wall-clock, untyped or unlabelled run, rejects a
reproducible one, loses replay determinism, mislabels an aggregate window,
domain or graph, or miscounts the window, therefore fails the check.

Modes:
  (default)           emit traces with cargo, check each, run spec mutations.
  --traces DIR        check previously emitted traces instead of running cargo.
  --rust-mutations    additionally apply each Rust source mutation, re-emit and
                      require the refinement check to fail (mutates the working
                      tree; requires COMPUTWIN_ALLOW_SOURCE_MUTATION=1).

Abstraction function (concrete -> abstract), applied per trace:
  config.graph      CheckedGraphDigest iff policy digest == independent digest
  config.scenario   CableCutScenario iff policy scenario == independent scenario
  config.seed       explicit seeds -> S1, S2 in first-seen order per engine;
                    "none-drawn" (an engine that consumes no randomness) is
                    an explicit seed; null -> Unseeded
  config.timing     fixed-step -> FixedStep; wall-clock -> WallClock
  config.identity   declared identity policy
  config.aggregator declared aggregation policy
  config.window     <<0, 4>> iff policy window == independent requested window
  config.domain     DomainHall1 iff policy domain == independent domain
  event identity    PersistedCable iff every event resolves every target to a
                    persisted identity of the checked GraphIR (connections and
                    transceivers for chaos; placement hierarchy nodes, the
                    typed Rack else the owning device, for packets)
  event cable       first execution: SeedCable(seed, 0); replay: same cable iff
                    the failure events (kind, identities, detail and tick) of
                    the ticks both executions ran are identical; events on
                    ticks only one execution ran are a timing effect (below)
  event tick        first execution: SeedTick(seed); replay: same iff the
                    replay executed exactly the same tick schedule, else +1
  stats.window      <<0, 4>> iff the aggregate states the requested window;
                    <<>> when it states none; the concrete pair otherwise
  stats.domain      DomainHall1 iff it states the independent domain;
                    Unstated when absent; Mismatched otherwise
  stats.graph       CheckedGraphDigest iff it states the independent digest
  stats.failures    1 (the abstract in-window count) iff the stated failure
                    count equals an independent recount of failure events in
                    the requested window, every event detail agrees with the
                    independent expected window detail when one is supplied
                    (packet runs: per-placement counter deltas from an un-reset
                    execution), and (replay only) the aggregate is identical
                    whenever the event sequence is identical; else 0
  verdict           the Rust decision's verdict
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
REPO = ROOT.parents[1]
sys.path.insert(0, str(REPO / "deploy/diag"))
from check_tlc_output import state_counts  # noqa: E402

sys.path.insert(0, str(ROOT))
from check_simulation_contract import MUTATIONS as SPEC_MUTATIONS  # noqa: E402

SCHEMA = "computwin.sim-refinement-trace/v1"
# (package, test target, test name, trace subdirectory, boundary witness required)
EMITTERS = (
    ("fabric-chaos", "simulation_refinement", "emit_simulation_refinement_traces", "chaos", True),
    ("fabric-sim", "simulation_refinement", "emit_packet_refinement_traces", "packet", False),
)
TRACE_ENV = "COMPUTWIN_SIM_REFINEMENT_OUT"

WINDOW = "<<0, 4>>"
SEED_TICK = {"S1": 1, "S2": 2, "Unseeded": 1}
SEED_CABLE = {"S1": "CableA", "S2": "CableB", "Unseeded": "CableA"}
OTHER_CABLE = {"CableA": "CableB", "CableB": "CableA"}


class TraceError(ValueError):
    """A trace document is malformed (harness failure, never a refinement verdict)."""


def tla(value):
    """Render a Python value as a TLA+ literal."""
    if isinstance(value, Raw):
        return value.text
    if isinstance(value, bool):
        return "TRUE" if value else "FALSE"
    if isinstance(value, int):
        if value < 0:
            raise TraceError("negative integers are outside the Naturals model")
        return str(value)
    if isinstance(value, str):
        if '"' in value or "\\" in value:
            raise TraceError(f"unsupported character in TLA string {value!r}")
        return f'"{value}"'
    if isinstance(value, tuple):
        return "<<" + ", ".join(tla(item) for item in value) + ">>"
    if isinstance(value, dict):
        return "[" + ", ".join(f"{key} |-> {tla(item)}" for key, item in value.items()) + "]"
    raise TraceError(f"cannot render {value!r}")


class Raw:
    def __init__(self, text):
        self.text = text


def require(document, key, kind):
    if key not in document:
        raise TraceError(f"trace field {key!r} is missing")
    value = document[key]
    if kind is not None and not isinstance(value, kind):
        raise TraceError(f"trace field {key!r} must be {kind}")
    return value


def window_pair(value):
    if value is None:
        return None
    if (not isinstance(value, dict) or set(value) != {"start", "stop"}
            or not all(isinstance(value[k], int) and value[k] >= 0 for k in value)):
        raise TraceError(f"malformed tick window {value!r}")
    return (value["start"], value["stop"])


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"))


def check_schema(schema):
    """Accept the one trace schema; any other is rejected with the common message."""
    if schema != SCHEMA:
        raise TraceError(f"unsupported refinement trace format: found {schema}, accepted {SCHEMA}")


def abstract_trace(trace, seed_labels):
    """Map one concrete trace to the five abstract states of SimulationTransition."""
    check_schema(trace.get("schema"))
    independent = require(trace, "independent", dict)
    policy = require(trace, "policy", dict)
    executions = require(trace, "executions", list)
    if len(executions) != 2:
        raise TraceError("a trace records exactly one execution and one replay")
    verdict = require(trace, "verdict", str)
    if verdict not in {"accepted", "rejected"}:
        raise TraceError(f"unknown verdict {verdict!r}")

    oracle_digest = require(independent, "graph_digest", str)
    oracle_scenario = require(independent, "scenario", str)
    oracle_window = window_pair(require(independent, "requested_window", dict))
    oracle_domain = require(independent, "domain", dict)
    persisted = set(require(independent, "persisted_identities", list))
    if not persisted or not oracle_digest:
        raise TraceError("the independent oracle must bind a digest and persisted identities")

    seed = require(policy, "seed", None)
    if seed is None:
        seed_label = "Unseeded"
    elif (isinstance(seed, int) and not isinstance(seed, bool)) or seed == "none-drawn":
        if seed not in seed_labels:
            if len(seed_labels) == 2:
                raise TraceError("the bounded model names at most two explicit seeds")
            seed_labels[seed] = ("S1", "S2")[len(seed_labels)]
        seed_label = seed_labels[seed]
    else:
        raise TraceError(f"malformed seed {seed!r}")
    timing = require(policy, "timing", str)
    timing_label = {"fixed-step": "FixedStep", "wall-clock": "WallClock"}.get(timing)
    identity_label = {"typed-persisted": "TypedPersisted",
                      "path-reconstructed": "PathReconstructed"}.get(
        require(policy, "identity", str))
    aggregator_label = {"window-and-domain": "WindowAndDomain",
                        "unlabelled": "Unlabelled"}.get(require(policy, "aggregation", str))
    if None in (timing_label, identity_label, aggregator_label):
        raise TraceError("unknown timing, identity or aggregation policy")

    graph_label = "CheckedGraphDigest" if require(policy, "graph_digest", str) == oracle_digest \
        else "UncheckedGraph"
    config = {
        "graph": graph_label,
        "scenario": "CableCutScenario" if require(policy, "scenario", str) == oracle_scenario
        else "OtherScenario",
        "seed": seed_label,
        "timing": timing_label,
        "identity": identity_label,
        "aggregator": aggregator_label,
        "window": Raw(WINDOW) if window_pair(require(policy, "window", dict)) == oracle_window
        else Raw("<<>>"),
        "domain": "DomainHall1" if require(policy, "domain", dict) == oracle_domain
        else "MismatchedDomain",
        "claimReproducible": require(policy, "claim_reproducible", bool),
    }

    def typed(events):
        for event in events:
            identities = require(event, "identities", list)
            if not identities or any(i not in persisted for i in identities):
                return False
        return True

    expected_details = independent.get("expected_details")

    def details_agree(events):
        if expected_details is None:
            return True
        for event in events:
            identities = require(event, "identities", list)
            if len(identities) != 1 or identities[0] not in expected_details:
                return False
            detail = require(event, "detail", dict)
            expected = expected_details[identities[0]]
            if any(detail.get(key) != value for key, value in expected.items()):
                return False
        return True

    def failures_in_window(events):
        start, stop = oracle_window
        return sum(1 for e in events
                   if require(e, "kind", str) == "failure" and start <= require(e, "tick", int) < stop)

    first_events = require(executions[0], "events", list)
    first_sequence = canonical(first_events)
    first_schedule = window_pair(require(executions[0], "executed", dict))
    replay_schedule = window_pair(require(executions[1], "executed", dict))
    common = (max(first_schedule[0], replay_schedule[0]), min(first_schedule[1], replay_schedule[1]))

    def common_ticks(events):
        return canonical([e for e in events if common[0] <= require(e, "tick", int) < common[1]])
    first_aggregate = require(executions[0], "aggregate", dict)
    abstract = []
    for index, execution in enumerate(executions):
        events = require(execution, "events", list)
        sequence = canonical(events)
        cable = SEED_CABLE[seed_label]
        if index == 1 and common_ticks(events) != common_ticks(first_events):
            cable = OTHER_CABLE[cable]
        tick = SEED_TICK[seed_label]
        if index == 1 and window_pair(require(execution, "executed", dict)) != first_schedule:
            tick += 1
        tag = "PersistedCable" if typed(events) else "ReconstructedPath"
        event = {"identity": (tag, cable), "tick": tick, "domain": "DomainHall1"}

        aggregate = require(execution, "aggregate", dict)
        stated_window = window_pair(aggregate.get("window"))
        if stated_window is None:
            window = Raw("<<>>")
        elif stated_window == oracle_window:
            window = Raw(WINDOW)
        else:
            window = stated_window
        stated_domain = aggregate.get("domain")
        domain = ("Unstated" if stated_domain is None
                  else "DomainHall1" if stated_domain == oracle_domain else "MismatchedDomain")
        stated_graph = aggregate.get("graph_digest")
        graph = ("None" if stated_graph is None
                 else "CheckedGraphDigest" if stated_graph == oracle_digest else "UncheckedGraph")
        consistent = (require(aggregate, "failures", int) == failures_in_window(events)
                      and details_agree(events))
        if index == 1 and sequence == first_sequence and canonical(aggregate) != canonical(first_aggregate):
            consistent = False  # statistics are not a function of the events
        if index == 1 and canonical(trace.get("replay_policy")) != canonical(policy):
            consistent = False  # a replay of a different policy is not a replay
        stats = {"window": window, "domain": domain, "graph": graph,
                 "failures": 1 if consistent else 0}
        abstract.append((event, stats))

    empty_stats = {"window": Raw("<<>>"), "domain": "Unstated", "graph": "None", "failures": 0}
    initial_config = {
        "graph": "CheckedGraphDigest", "scenario": "CableCutScenario", "seed": "Unseeded",
        "timing": "FixedStep", "identity": "TypedPersisted", "aggregator": "WindowAndDomain",
        "window": Raw(WINDOW), "domain": "DomainHall1", "claimReproducible": False,
    }
    s0 = {"phase": "configure", "config": initial_config, "events1": (), "events2": (),
          "stats1": empty_stats, "stats2": empty_stats, "verdict": "pending"}
    s1 = dict(s0, phase="first", config=config)
    s2 = dict(s1, phase="replay", events1=(abstract[0][0],), stats1=abstract[0][1])
    s3 = dict(s2, phase="decide", events2=(abstract[1][0],), stats2=abstract[1][1])
    s4 = dict(s3, phase="done", verdict=verdict)
    return [s0, s1, s2, s3, s4]


VARIABLES = ("phase", "config", "events1", "events2", "stats1", "stats2", "verdict")


def trace_module(states):
    rows = ",\n    ".join(tla(state) for state in states)
    load = lambda prime: "\n    ".join(  # noqa: E731
        f"/\\ {var}{prime} = TraceLog[i].{var}" for var in VARIABLES)
    return f"""---- MODULE SimulationTransitionTrace ----
EXTENDS SimulationTransition
VARIABLE cursor
TraceLog == <<
    {rows}
>>
Load(i) ==
    {load("")}
LoadNext(i) ==
    {load("'")}
TraceInit == cursor = 1 /\\ Load(1)
TraceNext == cursor < Len(TraceLog) /\\ cursor' = cursor + 1 /\\ LoadNext(cursor + 1)
TraceSpec == TraceInit /\\ [][TraceNext]_<<cursor, vars>>
TraceRefinesSpec == Init /\\ [][Next]_vars
====
"""


def trace_config(spec_config):
    constants = spec_config.split("CONSTANTS", 1)[1].split("INVARIANTS", 1)[0]
    invariants = spec_config.split("INVARIANTS", 1)[1].split("PROPERTIES", 1)[0]
    return ("SPECIFICATION TraceSpec\nCONSTANTS" + constants + "INVARIANTS" + invariants
            + "PROPERTIES\n    TraceRefinesSpec\n")


def run_tlc(spec_source, states, logs, name):
    """Return (ok, reason). ok means TLC replayed the whole trace with no violation."""
    with tempfile.TemporaryDirectory(prefix="sim-refinement-") as tmp:
        directory = Path(tmp)
        (directory / "SimulationTransition.tla").write_text(spec_source)
        (directory / "SimulationTransitionTrace.tla").write_text(trace_module(states))
        config = trace_config((ROOT / "SimulationTransition.cfg").read_text())
        (directory / "trace.cfg").write_text(config)
        result = subprocess.run([
            os.environ.get("TLC", "tlc"), str(directory / "SimulationTransitionTrace.tla"),
            "-config", str(directory / "trace.cfg"), "-metadir", str(directory / "states"),
            "-workers", "1", "-deadlock",
        ], cwd=directory, capture_output=True, text=True,
            timeout=int(os.environ.get("TLC_TIMEOUT", "300")))
    output = result.stdout + result.stderr
    (logs / f"{name}.log").write_text(output)
    errors = re.findall(r"^Error: (.*)$", output, re.M)
    if errors:
        semantic = [e for e in errors if "is violated" in e or "Action property" in e]
        if not semantic:
            raise TraceError(f"{name}: TLC failed without a semantic verdict: {errors}")
        return False, errors[0]
    _, distinct, queued = state_counts(output)
    if (result.returncode != 0 or queued != 0
            or "Model checking completed. No error has been found." not in output):
        raise TraceError(f"{name}: TLC did not complete (exit {result.returncode})")
    if distinct != len(states):
        raise TraceError(f"{name}: TLC replayed {distinct} of {len(states)} trace states")
    return True, f"{distinct} trace states refine the spec"


def emit_traces(out_dir):
    """Run every emitter into its own subdirectory; True when all succeeded."""
    ok = True
    for package, target, test, subdir, _ in EMITTERS:
        directory = out_dir / subdir
        directory.mkdir(parents=True, exist_ok=True)
        for stale in directory.glob("*.json"):
            stale.unlink()
        env = dict(os.environ, **{TRACE_ENV: str(directory)})
        command = ["cargo", "test", "--locked", "-p", package, "--test", target, "--",
                   "--exact", test, "--test-threads=1"]
        print("+ " + " ".join(command), flush=True)
        ok = subprocess.run(command, cwd=REPO, env=env).returncode == 0 and ok
    return ok


def load_trace_sets(out_dir):
    """[(subdir, boundary_witness_required, traces)] for every emitter."""
    return [(subdir, witness, load_traces(out_dir / subdir))
            for *_, subdir, witness in EMITTERS]


def load_traces(directory):
    paths = sorted(directory.glob("*.json"))
    if not paths:
        raise TraceError(f"no traces in {directory}")
    return [(path.stem, json.loads(path.read_text())) for path in paths]


def check_all(traces, spec_source, logs, label, quiet=False):
    """Check every trace; return the list of (name, ok, reason)."""
    seed_labels = {}
    results = []
    for name, trace in traces:
        states = abstract_trace(trace, seed_labels)
        ok, reason = run_tlc(spec_source, states, logs, f"{label}-{name}")
        results.append((name, ok, reason, states[-1]["verdict"]))
        if not quiet:
            print(f"{'PASS' if ok else 'FAIL'} {label} {name}: {reason}", flush=True)
    return results


def check_sets(sets, spec_source, logs, label, quiet=False):
    """Check every trace of every engine (seed labels are assigned per engine)."""
    return [(subdir, check_all(traces, spec_source, logs, f"{label}-{subdir}", quiet))
            for subdir, _witness, traces in sets]


def require_baseline(results):
    failed = [r for r in results if not r[1]]
    if failed:
        raise SystemExit("refinement check failed: " + "; ".join(f"{n}: {why}" for n, _, why, _ in failed))
    verdicts = {verdict for *_, verdict in results}
    if verdicts != {"accepted", "rejected"}:
        raise SystemExit(f"vacuous trace set: verdicts {sorted(verdicts)} must include both")


def require_other_version_rejection(sets):
    """The one schema is read and any other is refused as a refinement input: a copy
    of each freshly emitted trace relabelled with another version must not abstract."""
    other = SCHEMA[:-1] + "2"
    for subdir, _witness, traces in sets:
        for name, trace in traces:
            relabelled = dict(trace, schema=other)
            try:
                abstract_trace(relabelled, {})
            except TraceError as error:
                expected = f"unsupported refinement trace format: found {other}, accepted {SCHEMA}"
                if str(error) != expected:
                    raise SystemExit(f"{subdir}/{name} was refused with {error!s}, not {expected}")
                continue
            raise SystemExit(f"{subdir}/{name} relabelled {other} was accepted as a refinement input")
    print(f"PASS schema {other} is rejected with the common message", flush=True)


def require_boundary_witness(traces):
    """Window-boundary controls need an accepted trace with failures on both edges."""
    for _name, trace in traces:
        if trace["verdict"] != "accepted":
            continue
        window = window_pair(trace["independent"]["requested_window"])
        ticks = {e["tick"] for e in trace["executions"][0]["events"] if e["kind"] == "failure"}
        if window[0] in ticks and window[1] in ticks:
            return
    raise SystemExit("no accepted trace has failure events at both window edges; "
                     "the window-boundary controls would be vacuous")


# Spec mutations of the execution actions (the decision-clause deletions are
# shared with check_simulation_contract.py): (name, exact original, replacement).
EXECUTION_MUTATIONS = (
    ("event-tick-ignores-wall-clock",
     '(IF config.timing = "WallClock" THEN offset ELSE 0)', "0"),
    ("aggregate-omits-window",
     'THEN [window |-> Window, domain |-> "DomainHall1",',
     'THEN [window |-> NoWindow, domain |-> "DomainHall1",'),
    ("aggregate-ignores-aggregator-policy",
     'IN IF config.aggregator = "WindowAndDomain"', "IN IF TRUE"),
)


def spec_mutations(traces, source, logs):
    mutations = [(name, "\n" + clause, "\n") for name, clause, _ in SPEC_MUTATIONS]
    mutations += list(EXECUTION_MUTATIONS)
    for name, original, replacement in mutations:
        if source.count(original) != 1:
            raise SystemExit(f"spec mutation {name} must apply exactly once")
        mutated = source.replace(original, replacement, 1)
        results = check_sets(traces, mutated, logs, f"spec-mutation-{name}", quiet=True)
        killed = [(n, why) for _, rs in results for n, ok, why, _ in rs if not ok]
        if not killed:
            raise SystemExit(f"spec mutation {name} survived every engine trace")
        print(f"PASS spec mutation {name}: killed by {killed[0][0]} ({killed[0][1]})", flush=True)


# Rust mutations: (name, file, exact original text, replacement). Each must make
# the refinement check fail on freshly emitted engine traces.
RUST_MUTATIONS = (
    ("decision-ignores-seed", "crates/fabric-chaos/src/run.rs",
     "        && matches!(first.policy.seed, SeedPolicy::Explicit(_))\n",
     "        && true\n"),
    ("decision-ignores-timing", "crates/fabric-chaos/src/run.rs",
     "        && first.policy.timing == TimingPolicy::FixedStep\n",
     "        && true\n"),
    ("decision-ignores-identity", "crates/fabric-chaos/src/run.rs",
     "        && typed_events(desired, first)\n        && typed_events(desired, replay)\n",
     "        && true\n"),
    ("decision-ignores-labels", "crates/fabric-chaos/src/run.rs",
     "        && labelled_aggregate(&digest, first)\n        && labelled_aggregate(&digest, replay)\n",
     "        && true\n"),
    ("decision-rejects-everything", "crates/fabric-chaos/src/run.rs",
     "if reproducible {\n        Verdict::Accepted\n",
     "if reproducible && false {\n        Verdict::Accepted\n"),
    ("window-includes-stop-tick", "crates/fabric-chaos/src/stats.rs",
     "window.start <= tick && tick < window.stop",
     "window.start <= tick && tick <= window.stop"),
    ("window-excludes-start-tick", "crates/fabric-chaos/src/stats.rs",
     "window.start <= tick && tick < window.stop",
     "window.start < tick && tick < window.stop"),
    ("aggregate-drops-domain", "crates/fabric-chaos/src/run.rs",
     "        domain: Some(domain.clone()),\n",
     "        domain: None,\n"),
    ("engine-drops-persisted-identity", "crates/fabric-chaos/src/engine.rs",
     "        target.cable_identity = self.persisted_cable_identity(link);\n",
     "        target.cable_identity = None;\n"),
    ("explicit-seed-ignored", "crates/fabric-chaos/src/run.rs",
     "        SeedPolicy::Explicit(seed) => seed,\n",
     "        SeedPolicy::Explicit(_) => rand::random(),\n"),
    ("packet-window-without-reset", "crates/fabric-sim/src/run.rs",
     "    engine.reset_statistics();\n", ""),
    ("packet-placement-identity-from-label", "crates/fabric-sim/src/run.rs",
     "        let identity = hierarchy_identity(placement.placement_id);\n",
     "        let identity = placement.placement_label.clone();\n"),
    ("packet-decision-ignores-identity", "crates/fabric-sim/src/run.rs",
     "        && typed_events(&placements, first)\n        && typed_events(&placements, replay)\n",
     "        && true\n"),
    ("packet-decision-ignores-labels", "crates/fabric-sim/src/run.rs",
     "        && labelled_aggregate(&digest, first)\n        && labelled_aggregate(&digest, replay)\n",
     "        && true\n"),
    ("packet-decision-rejects-everything", "crates/fabric-sim/src/run.rs",
     "if reproducible {\n        Verdict::Accepted\n",
     "if reproducible && false {\n        Verdict::Accepted\n"),
    ("packet-aggregate-drops-domain", "crates/fabric-sim/src/run.rs",
     "        domain: Some(manifest.domain.clone()),\n",
     "        domain: None,\n"),
    ("packet-placement-aggregate-drops-forwarding", "crates/fabric-sim/src/stats.rs",
     "            .checked_add(stat.packets_forwarded())\n            .ok_or(AggregationError::AggregateOverflow {",
     "            .checked_add(0)\n            .ok_or(AggregationError::AggregateOverflow {"),
    ("packet-aggregate-drops-delivery", "crates/fabric-sim/src/stats.rs",
     "            .checked_add(stat.packets_delivered())\n            .ok_or(AggregationError::AggregateOverflow {",
     "            .checked_add(0)\n            .ok_or(AggregationError::AggregateOverflow {"),
    ("packet-placement-aggregate-misstates-window", "crates/fabric-sim/src/stats.rs",
     "                window: scope.window,\n                domain: scope.domain.clone(),\n                placement_id,\n",
     "                window: scope.window.map(|w| TickWindow { start: 0, stop: w.stop }),\n"
     "                domain: scope.domain.clone(),\n                placement_id,\n"),
    ("packet-scope-ignores-reset", "crates/fabric-sim/src/stats.rs",
     "            start: engine.statistics_start_tick(),\n",
     "            start: 0,\n"),
)


def rust_mutations(logs, spec_source):
    if os.environ.get("COMPUTWIN_ALLOW_SOURCE_MUTATION") != "1":
        raise SystemExit("--rust-mutations edits Rust sources; set COMPUTWIN_ALLOW_SOURCE_MUTATION=1")
    survivors = []
    for name, relative, original, replacement in RUST_MUTATIONS:
        path = REPO / relative
        source = path.read_text()
        if source.count(original) != 1:
            raise SystemExit(f"Rust mutation {name} must apply exactly once in {relative}")
        try:
            path.write_text(source.replace(original, replacement, 1))
            out = Path(tempfile.mkdtemp(prefix=f"sim-mutant-{name}-"))
            if not emit_traces(out):
                raise SystemExit(f"Rust mutation {name}: the emitter itself failed; "
                                 "a mutant must be killed by the refinement check, not the harness")
            results = check_sets(load_trace_sets(out), spec_source, logs,
                                 f"rust-mutation-{name}", quiet=True)
            shutil.rmtree(out, ignore_errors=True)
        finally:
            path.write_text(source)
            os.utime(path)
        killed = [(n, why) for _, rs in results for n, ok, why, _ in rs if not ok]
        if killed:
            print(f"PASS Rust mutation {name}: killed by {killed[0][0]} ({killed[0][1]})", flush=True)
        else:
            print(f"FAIL Rust mutation {name}: survived", flush=True)
            survivors.append(name)
    if survivors:
        raise SystemExit("Rust mutations survived: " + ", ".join(survivors))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--traces", type=Path, help="check emitted traces instead of running cargo")
    parser.add_argument("--rust-mutations", action="store_true")
    parser.add_argument("--skip-spec-mutations", action="store_true")
    args = parser.parse_args(argv)
    logs = Path(os.environ.get("TLC_META_ROOT", REPO / "target/tlc-states")) / "simulation-refinement"
    logs.mkdir(parents=True, exist_ok=True)
    spec_source = (ROOT / "SimulationTransition.tla").read_text()
    if args.traces:
        trace_dir = args.traces
    else:
        trace_dir = logs / "traces"
        if not emit_traces(trace_dir):
            raise SystemExit("trace emitter failed")
    sets = load_trace_sets(trace_dir)
    require_other_version_rejection(sets)
    for _subdir, results in check_sets(sets, spec_source, logs, "engine"):
        require_baseline(results)
    for _subdir, witness, traces in sets:
        if witness:
            require_boundary_witness(traces)
    if not args.skip_spec_mutations:
        spec_mutations(sets, spec_source, logs)
    if args.rust_mutations:
        rust_mutations(logs, spec_source)


if __name__ == "__main__":
    try:
        main()
    except TraceError as error:
        raise SystemExit(f"FAIL harness: {error}")
