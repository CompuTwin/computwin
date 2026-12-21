"""Check the physical CLI's public build and saved model against the original generated-fabric oracles."""

import argparse
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
import json
from pathlib import Path
import sys
import tempfile

TESTS_DIR = Path(__file__).resolve().parent
ROOT = TESTS_DIR.parents[1]
sys.path.insert(0, str(TESTS_DIR))
sys.path.insert(0, str(ROOT / "tests/fixtures/native_diag"))
sys.path.insert(0, str(ROOT / "physical"))
import design_space
import native_gate as gate
from engine import Snapshot
import corpus
from invariants import verify_physical_invariants


def compare_wiring(model, family, parameters, expected):
    (tier_data,) = model.db.execute(
        "select value from design_fact where name='switch_tiers'"
    ).fetchone()
    tiers = [tier["name"] for tier in json.loads(tier_data)]
    assert tiers == expected["tiers"], f"physical tiers {tiers} differ from {expected['tiers']}"
    switches = {}
    cables = {}
    pending = [(model.top, "")]
    while pending:
        path, name = pending.pop()
        kind = model.locate(path)["kind"]
        if kind == "connection":
            # The original generators use single-mode cable specifications.
            # Count the installed configuration only after checking both physical ends below.
            modes = model.component(path)["modes"]
            assert len(modes) == 1, f"expected a unique cable configuration on {path}: {list(modes)}"
            cables[path] = next(iter(modes.values()))
        elif kind == "switch":
            switches[path] = name
        for local, physical in model.db.execute(
            "select name, physical_name from cell where owner=?", (model.definition(path),)
        ):
            pending.append((f"{path}/{local}", f"{name}/{physical}".lstrip("/")))
    observed = len(switches), len(cables)
    wanted = expected["switches"], expected["cables"]
    assert observed == wanted, f"observed switch and cable counts {observed}, expected {wanted}"
    addresses = {}
    for path, name in switches.items():
        pins = model.db.execute(
            "select pin,terminal from physical_port where owner=?", (model.definition(path),)
        )
        for pin, terminal in pins:
            addresses[f"{path}:{pin}"] = f"{name}/{terminal}"
    links = set()
    configured = {}
    port_modes = {}
    degrees = Counter({name: 0 for name in switches.values()})
    for address, endpoint in addresses.items():
        for link in model.connections(address):
            cable = link["connection"]
            mode = cables[cable]
            if address not in port_modes:
                terminal_modes = model.facts(address)["modes"]["value"]
                port_modes[address] = {(m["protocol"], m["rate_bps"]) for m in terminal_modes.values()}
            assert (mode["protocol"], mode["rate_bps"]) in port_modes[address], (address, cable, mode)
            configured.setdefault(cable, set()).add(address)
            peer = addresses[link["peer"]]
            links.add(frozenset((endpoint, peer)))
            degrees[switches[address.rsplit(":", 1)[0]]] += 1
    assert configured.keys() == cables.keys(), "configured cable count differs from installed wiring"
    assert all(len(ends) == 2 for ends in configured.values()), "cable lacks two configured ends"
    assert links == gate.expected_links(family, parameters), "physical port pairs differ"
    assert sorted(degrees.values()) == expected["degrees"], "physical degrees differ"


def check(point):
    family, params = point
    expected = gate.expected(family, params)
    try:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = gate.write_project(root, family, gate.TEMPLATES[family], params)

            def inspect(candidate):
                verify_physical_invariants(candidate)
                with Snapshot(candidate) as model:
                    compare_wiring(model, family, params, expected)

            shared = corpus.check(
                manifest,
                negative=None,
                expect_guard=not expected["valid"],
                snapshot_check=inspect if expected["valid"] else None,
            )
            result = {
                "expected": shared["expected"],
                "passed": shared["passed"],
            }
            if not shared["passed"]:
                cand = shared.get("candidate", {})
                result["error"] = (
                    cand.get("invariant_error")
                    or cand.get("validation_diagnostic")
                    or cand.get("report_diagnostic")
                    or cand.get("diagnostic")
                    or "generated design differed from the expected oracle"
                )
    except Exception as error:
        result = {
            "expected": "build" if expected["valid"] else "guard rejection",
            "passed": False,
            "error": str(error),
        }
    return {"family": family, "parameters": params, **result}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jobs", type=int, default=1)
    parser.add_argument("--matrix", action="store_true", help="use the original compact matrix")
    parser.add_argument("--family", choices=design_space.DOMAINS)
    args = parser.parse_args()
    dims = ({f: data["dimensions"] for f, data in json.loads(gate.DIMENSIONS.read_text())["families"].items()}
            if args.matrix else design_space.DOMAINS)
    points = [(f, p) for f, domains in dims.items() if not args.family or f == args.family
              for p in gate.points(f, domains)]
    with ProcessPoolExecutor(max_workers=args.jobs) as pool:
        failures = 0
        for result in pool.map(check, points):
            print(json.dumps(result), flush=True)
            failures += not result["passed"]
    return int(not points or bool(failures))


if __name__ == "__main__":
    sys.exit(main())
