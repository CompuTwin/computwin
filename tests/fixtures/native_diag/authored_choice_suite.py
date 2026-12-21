"""Independent finite-choice laws for the public normalized builder and readers."""
import argparse
from copy import deepcopy
from dataclasses import dataclass
from decimal import Decimal
from hashlib import sha256
from itertools import product
import json
from math import isqrt
from pathlib import Path
import os
import re
import shutil
import subprocess
import tempfile

import z3

FIXTURE = Path(__file__).resolve().parent.parent / "verilog" / "ranked-route-stock"
RACK_FIXTURE = FIXTURE.with_name("ranked-rack-pool")
REQUEST = "site/link0"
RACK_SWITCH = "site/row/rack/sw"
RACK_OBJECTIVE = "RT_PREFERRED_RACK_U"
PORT_OBJECTIVE = "RT_PREFERRED_PORT"
ROUTE = "RT_PREFERRED_ROUTE"
STOCK = "RT_PREFERRED_CABLE_STOCK"
ROUTES = (("a0x", "a0y"), ("b0x", "b0y", "b0z"))
STOCKS = tuple(f"example.stock-{suffix}.v1" for suffix in "abc")


@dataclass(frozen=True)
class Case:
    name: str
    objectives: tuple
    route_order: tuple
    stock_order: tuple
    stocks: tuple
    winner: tuple
    tied: bool = False


def write_constraints(path, values, omitted=()):
    lines = []
    origins = {}
    for line in path.read_text().splitlines():
        words = line.split()
        if len(words) >= 2 and words[0] == "set_property":
            prop = words[1]
            if prop in omitted:
                continue
            if prop in values or prop in ("RT_ROUTE_POLICY", "RT_REQUIRED_ROUTE"):
                assert prop not in origins, f"duplicate fixture clause {prop}"
                origins[prop] = len(lines) + 1
            if prop in values:
                line = f"set_property {prop} {{{values[prop]}}} [get_cells {REQUEST}]"
        lines.append(line)
    assert values.keys() <= origins.keys()
    path.write_text("\n".join(lines) + "\n")
    return origins


def authored_project(destination, case):
    shutil.copytree(FIXTURE, destination)
    manifest_path = destination / "design.json"
    manifest = json.loads(manifest_path.read_text())
    manifest["objectives"] = case.objectives
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")

    spec_path = destination / "devices.json"
    specs = json.loads(spec_path.read_text())
    if STOCKS[2] in case.stocks:
        extra = deepcopy(next(row for row in specs["components"] if row["id"] == STOCKS[1]))
        extra["id"] = STOCKS[2]
        extra["facts"]["length"]["value"]["literal"] = 10000
        specs["components"].append(extra)
        spec_path.write_text(json.dumps(specs, indent=2) + "\n")

    script_path = destination / "constraints.tcl"
    values = {
        ROUTE: " ".join("{" + " ".join(route) + "}" for route in case.route_order),
        STOCK: " ".join(case.stock_order),
        # Deliberately reverse the hard list. The source order of a permitted
        # set cannot decide the winner of a rank tie.
        "RT_ALLOWED_CABLE_STOCK": " ".join(reversed(case.stocks)),
    }
    origins = write_constraints(script_path, values)
    return specs, sha256(script_path.read_bytes()).hexdigest(), origins


def authored_lengths(specs, stocks):
    route_segments = next(row["physical_context"]["pathways"][0]["segments"]
                          for row in specs["components"] if row["id"] == "example.site.v1")
    by_id = {row["id"]: row for row in route_segments}
    routes = {}
    for route in ROUTES:
        previous = "l0"
        length = 0
        for segment in map(by_id.__getitem__, route):
            assert segment["from"] == previous
            previous = segment["to"]
            points = segment["polyline"]
            for a, b in zip(points, points[1:]):
                changes = [abs(x - y) for x, y in zip(a, b) if x != y]
                assert len(changes) == 1, "fixture lengths use axis-aligned coordinates in metres"
                length += changes[0] * 1000
        assert previous == "r0"
        routes[route] = length
    stock_lengths = {row["id"]: row["facts"]["length"]["value"]["literal"]
                     for row in specs["components"] if row["id"] in stocks}
    assert set(stock_lengths) == set(stocks)
    return routes, stock_lengths


def rank(order, value):
    return order.index(value) if value in order else len(order)


class RouteOracle:
    def __init__(self, case, specs):
        self.case = case
        self.routes, self.stocks = authored_lengths(specs, case.stocks)
        self.candidates = list(product(sorted(self.routes), sorted(self.stocks)))
        self.legal = [pair for pair in self.candidates if self.fits(pair)]
        self.indices = {
            ROUTE: dict(zip(sorted(self.routes), range(len(self.routes)))),
            STOCK: dict(zip(sorted(self.stocks), range(len(self.stocks)))),
        }

    def fits(self, pair):
        route, stock = pair
        return self.stocks[stock] >= self.routes[route]

    def ranks_of(self, pair):
        route, stock = pair
        ranks = {ROUTE: rank(self.case.route_order, route), STOCK: rank(self.case.stock_order, stock)}
        return tuple(ranks[objective] for objective in self.case.objectives)

    def z3_proof(self, winner, *, negative=False):
        route, stock = winner
        route_index = self.indices[ROUTE][route]
        stock_index = self.indices[STOCK][stock]
        width = len(self.stocks)

        route_choice, stock_choice = z3.Ints("route_choice stock_choice")

        def piecewise(variable, values):
            expression = values[-1]
            for i in range(len(values) - 2, -1, -1):
                expression = z3.If(variable == i, values[i], expression)
            return expression

        route_keys, stock_keys = sorted(self.routes), sorted(self.stocks)
        costs = {
            ROUTE: piecewise(route_choice, [rank(self.case.route_order, key) for key in route_keys]),
            STOCK: piecewise(stock_choice, [rank(self.case.stock_order, key) for key in stock_keys]),
        }
        first, second = (costs[key] for key in self.case.objectives)
        best_first, best_second = self.ranks_of(winner)
        equal = z3.And(first == best_first, second == best_second)
        earlier = route_choice * width + stock_choice < route_index * width + stock_index
        better = z3.Or(first < best_first, z3.And(first == best_first, second < best_second))
        solver = z3.Solver()
        solver.set(timeout=20_000)
        solver.add(0 <= route_choice, route_choice < len(route_keys), 0 <= stock_choice, stock_choice < width)
        solver.add(piecewise(stock_choice, [self.stocks[key] for key in stock_keys]) >=
                   piecewise(route_choice, [self.routes[key] for key in route_keys]))

        statuses = [
            solver.check(route_choice == self.indices[ROUTE][r], stock_choice == self.indices[STOCK][s])
            for r, s in self.candidates
        ]
        assert statuses == [z3.sat if self.fits(pair) else z3.unsat for pair in self.candidates]
        assert statuses[route_index * width + stock_index] == z3.sat, (
            f"installed stock cannot follow selected route {winner}"
        )
        verdicts = [solver.check(better), solver.check(equal, earlier)]
        if negative:
            assert verdicts[0] == z3.sat, f"Z3 failed to find a better candidate than {winner}"
        else:
            assert verdicts == [z3.unsat, z3.unsat], (winner, verdicts)
        return list(map(str, verdicts))

    def expected_rejection(self, pair):
        route, stock = pair
        return (f"physical route {REQUEST}: authored cable stock is shorter than assigned route "
                f"({self.stocks[stock] // 1000} m < {self.routes[route] // 1000} m)")


def invoke(binary, arguments, *, retired=False, succeeds=True):
    env = dict(os.environ, COMPUTWIN_STAGE_TIMING="1")
    env.pop("RUST_LOG", None)
    env.setdefault("RAYON_NUM_THREADS", "2")
    if retired:
        env["COMPUTWIN_YOSYS"] = "/authored-choice-source-retired/yosys"
    result = subprocess.run([binary, *map(str, arguments)], env=env, capture_output=True,
                            text=True, timeout=300)
    assert result.returncode == (0 if succeeds else 1), (arguments, result.stdout, result.stderr)
    assert all(marker not in result.stderr for marker in ("flat_fabric_expand", "validate_flat_view"))
    return result


def checked_report(binary, input_path, *, retired=False):
    report = json.loads(invoke(binary, ["validate", input_path, "--require-checked", "--format", "json"],
                            retired=retired).stdout)
    assert report.pop("duration_ms") >= 0
    assert report["passed"] and report["checks"]
    assert report["authority"] == {"policy": "require_checked", "evidence_level": "checked",
                                   "policy_satisfied": True}
    return report


def inspect(binary, input_path, *, retired=False):
    return json.loads(invoke(binary, ["inspect", input_path], retired=retired).stdout)


def chosen_pair(facts):
    routes = facts["resolution"]["selected_routes"]
    requests = facts["link_requests"]
    assert len(routes) == len(requests) == 1
    route = routes[0]
    realization, = requests[0]["fact"]["realizations"]
    assert route["target"] == REQUEST and not route["pinned"]
    assert realization["request"] == "link0"
    return tuple(route["segments"]), realization["stock"]


def verify_rows(facts, oracle, script_sha, origins):
    evidence = facts["resolution"]
    assert evidence["objectives"] == list(oracle.case.objectives)
    assert len(evidence["candidates"]) == len(oracle.candidates)
    for row, pair in zip(evidence["candidates"], oracle.candidates):
        route, stock = pair
        assert row["routes"] == [{"target": REQUEST, "segments": list(route), "pinned": False,
                                  "sources": [{"file": "constraints.tcl", "line": origins["RT_REQUIRED_ROUTE"]}]}]
        assert row["feasible"] == oracle.fits(pair), pair
        assert row.get("constraint_warnings", 0) == row.get("isolation_findings", 0) == 0
        if row["feasible"]:
            assert row["objective_ranks"] == [[r] for r in oracle.ranks_of(pair)], pair
            assert row["rejection"] is None and "constraint_failure" not in row, pair
            continue
        assert row["objective_ranks"] is None
        reason = oracle.expected_rejection(pair)
        assert row["rejection"] == reason, (pair, row["rejection"])
        failure = row["constraint_failure"]
        diagnostic, = failure["diagnostics"]
        assert failure["class"] == diagnostic["code"] == "hard_requirement"
        assert diagnostic["message"] == reason and diagnostic["source_refs"] == []
        obligations = diagnostic["obligations"]
        assert [row["property"] for row in obligations] == ["RT_ROUTE_POLICY", "RT_REQUIRED_ROUTE", ROUTE]
        assert [row["value"] for row in obligations] == [
            "fixed", [" ".join(path) for path in ROUTES], [" ".join(path) for path in oracle.case.route_order]]
        for obligation in obligations:
            line = origins[obligation["property"]]
            assert obligation["target"] == REQUEST and obligation["kind"] == "cell"
            assert not obligation["is_default"]
            assert obligation["source_refs"] == [
                {"line": line, "document": {"path": "constraints.tcl", "sha256": script_sha}}]

    winner = chosen_pair(facts)
    oracle.z3_proof(winner)
    assert winner == oracle.case.winner, winner
    route, stock = winner
    tied = [p for p in oracle.legal if oracle.ranks_of(p) == oracle.ranks_of(winner)]
    assert len(tied) == (2 if oracle.case.tied else 1), tied
    assignment, = facts["cable_route_assignments"]["classes"]
    assert assignment["assignment"] == {"cable_id": REQUEST, "policy": "fixed",
                                          "pathway_segments": list(route)}
    assert assignment["instances"] == facts["cable_route_assignments"]["assignment_count"] == "1"
    optical, = facts["optical_budgets"]["classes"]
    assert optical["path"] == [{"kind": "cable", "specification": stock,
                                 "length_nm": oracle.stocks[stock] * 1_000_000}]
    route_pref, = evidence["route_preference_assessments"]
    assert route_pref == {"target": REQUEST, "segments": list(route), "sources": [
        {"file": "constraints.tcl", "line": origins[ROUTE]}], "rank": rank(oracle.case.route_order, route)}
    stock_pref, = facts["preference_assessments"]
    assert stock_pref == {"target": REQUEST, "cable": REQUEST, "property": "PreferredCableStock",
                          "sources": [{"file": "constraints.tcl", "line": origins[STOCK]}],
                          "rank": rank(oracle.case.stock_order, stock)}


def hashes(archive):
    return {file.relative_to(archive): sha256(file.read_bytes()).hexdigest()
            for file in archive.rglob("*") if file.is_file()}


def checked_cycle(binary, source, archive, fields):
    entry = source / "design.json"
    invoke(binary, ["build", entry, "-o", archive, "--require-checked"])
    assert {p.name for p in archive.iterdir()} == {"model.sqlite", "trust"}
    original = hashes(archive)
    expected = checked_report(binary, entry)
    source_facts = inspect(binary, entry)["producer_facts"]
    source.rename(source.with_name(f"retired-{source.name}"))
    assert not entry.exists()
    views = []
    for input_path in (archive, archive / "model.sqlite"):
        assert checked_report(binary, input_path, retired=True) == expected
        view = inspect(binary, input_path, retired=True)
        views.append(view)
        for field in fields:
            assert view["producer_facts"][field] == source_facts[field], (source.name, field)
    assert views[0] == views[1]
    assert hashes(archive) == original
    return views[0]["producer_facts"]


def verify_case(binary, work, case):
    source = work / case.name
    archive = source.with_suffix(".graph")
    specs, script_sha, origins = authored_project(source, case)
    oracle = RouteOracle(case, specs)
    # Pin the independent expected winner and verify the SMT law before
    # looking at any compiler outputs for this case.
    verdicts = oracle.z3_proof(case.winner)
    assert oracle.legal == [pair for pair in oracle.candidates if pair != (ROUTES[1], STOCKS[0])]
    print(f"{case.name}: routes {list(oracle.routes.values())}mm, stocks {list(oracle.stocks.values())}mm, "
          f"{len(oracle.legal)}/{len(oracle.candidates)} feasible, winner {case.winner}, "
          f"Z3 strictly-better / tied-earlier: {' '.join(verdicts[-2:])}", flush=True)

    fields = ("cable_route_assignments", "constraint_evaluation", "constraints", "link_requests",
              "optical_budgets", "physical_route_context", "preference_assessments", "resolution")
    facts = checked_cycle(binary, source, archive, fields)
    verify_rows(facts, oracle, script_sha, origins)

    if case.name == "route-first":
        facts = deepcopy(facts)
        facts["link_requests"][0]["fact"]["realizations"][0]["stock"] = STOCKS[0]
        try:
            oracle.z3_proof(chosen_pair(facts))
        except AssertionError as error:
            assert "installed stock cannot follow selected route" in str(error)
        else:
            raise AssertionError("the independent comparison accepted the deliberately wrong stock")
        oracle.z3_proof((ROUTES[0], STOCKS[0]), negative=True)


def verify_bad_stock(binary, work):
    source = work / "bad-stock"
    shutil.copytree(FIXTURE, source)
    entry = source / "design.json"
    manifest = json.loads(entry.read_text())
    manifest["objectives"] = []
    entry.write_text(json.dumps(manifest))
    script_path = source / "constraints.tcl"
    values = {
        "RT_ALLOWED_CABLE_STOCK": STOCKS[0],
        "RT_REQUIRED_ROUTE": "{" + " ".join(ROUTES[1]) + "}",
    }
    write_constraints(script_path, values, omitted=(ROUTE, STOCK))
    archive = work / "bad-stock.graph"
    result = invoke(binary, ["build", entry, "-o", archive, "--require-checked"], succeeds=False)
    assert f"physical route {REQUEST}" in result.stderr and "5 m < 8 m" in result.stderr, result.stderr
    assert not (archive / "model.sqlite").exists()
    print("bad-stock: authored long route with short cable rejected without publishing", flush=True)


def rack_pool_case(binary, work, name, objectives, winner):
    source = work / name
    shutil.copytree(RACK_FIXTURE, source)
    manifest_path = source / "design.json"
    manifest = json.loads(manifest_path.read_text())
    manifest["objectives"] = objectives
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")

    def nanometres(mm):
        value = Decimal(mm) * 1_000_000
        assert value == int(value)
        return int(value)

    authored = (source / "constraints.tcl").read_text()
    clauses = {key: values.split() for key, values in
               re.findall(r"^set_property (RT_[A-Z_]+) \{([^}]+)\}", authored, re.M)}
    rack_x, rack_y, rack_z = map(nanometres, clauses["RT_POSITION_MM"])
    peer_x, peer_y, peer_z = map(nanometres, clauses["RT_CONNECTOR_POSITION_MM"])
    starts = sorted(map(int, clauses["RT_ALLOWED_RACK_U"]))
    start_order = list(map(int, clauses[RACK_OBJECTIVE]))
    port_order = clauses[PORT_OBJECTIVE]

    specs = {spec["kind"]: spec for spec in json.loads((source / "devices.json").read_text())["components"]}
    rack = specs["rack"]
    switch = specs["switch"]
    assert specs["row"]["rack_facing"] == "+z"
    assert all(face["face"] == "front" and face["x_mm"] == "0" for face in switch["port_geometry"])
    offsets = {face["terminals"][0]: nanometres(face["y_mm"]) for face in switch["port_geometry"]}
    ports = sorted(switch["interfaces"]["p"]["binding"]["allowed"])
    assert set(offsets) == set(ports) and len(ports) == len(starts) == 2
    cable_length = nanometres(specs["cable"]["facts"]["length"]["value"]["literal"])
    pitch = nanometres(rack["rack_geometry"]["u_pitch_mm"])
    floor = nanometres(rack["rack_geometry"]["u_origin_mm"])
    front_z = rack_z + nanometres(rack["facts"]["depth"]["value"]["literal"]) // 2

    def distance_squared(port, start):
        y = rack_y + floor + (start - 1) * pitch + port
        return (rack_x - peer_x) ** 2 + (y - peer_y) ** 2 + (front_z - peer_z) ** 2

    start, face = z3.Ints("rack_start pool_face")
    solver = z3.Solver()
    solver.set(timeout=20_000)
    solver.add(z3.Or(*(start == u for u in starts)), z3.Or(face == 0, face == 1))
    solver.add(distance_squared(z3.If(face == 0, offsets[ports[0]], offsets[ports[1]]), start)
               <= cable_length ** 2)
    costs = {
        RACK_OBJECTIVE: z3.If(start == start_order[0], 0, 1),
        PORT_OBJECTIVE: z3.If(face == ports.index(port_order[0]), 0, 1),
    }
    first, second = (costs[key] for key in objectives)

    def ranks(port, rack_u):
        values = {RACK_OBJECTIVE: start_order.index(rack_u), PORT_OBJECTIVE: port_order.index(port)}
        return [values[key] for key in objectives]

    def prove(selected):
        slot, unit = selected
        assert solver.check(start == unit, face == ports.index(slot)) == z3.sat
        a, b = ranks(slot, unit)
        assert solver.check(z3.Or(first < a, z3.And(first == a, second < b))) == z3.unsat

    pairs = list(product(ports, starts))
    legal = [solver.check(start == unit, face == ports.index(slot)) for slot, unit in pairs]
    assert legal == [z3.unsat, z3.sat, z3.sat, z3.unsat]
    prove(winner)
    print(f"{name}: {list(zip(pairs, map(str, legal)))}, winner {winner}, Z3 strictly-better: unsat",
          flush=True)

    fields = ("constraints", "constraint_evaluation", "hierarchy_context", "physical_route_context",
              "resolution")
    facts = checked_cycle(binary, source, source.with_suffix(".graph"), fields)
    evidence = facts["resolution"]
    assert evidence["objectives"] == list(objectives)
    assert len(evidence["candidates"]) == len(pairs)
    for (port, unit), status, row in zip(pairs, legal, evidence["candidates"]):
        decision, = row["ports"]
        placement, = row["placements"]
        assert (decision["owner"], decision["interface"], decision["position"]) == (RACK_SWITCH, "p", 0)
        assert decision["terminal"] == port and not decision["pinned"]
        assert placement["target"] == RACK_SWITCH and placement["start_u"] == unit
        assert row["feasible"] == (status == z3.sat)
        if row["feasible"]:
            assert row["objective_ranks"] == [[rank] for rank in ranks(port, unit)]
            assert row["rejection"] is None and "constraint_failure" not in row
        else:
            assert row["objective_ranks"] is None
            assert row["constraint_failure"]["class"] == "hard_requirement"
            diagnostic, = row["constraint_failure"]["diagnostics"]
            assert diagnostic["message"] == row["rejection"] and "physical reach site/cable" in row["rejection"]
            match = re.search(r"the ([0-9.]+) mm minimum straight-line distance", row["rejection"])
            squared = distance_squared(offsets[port], unit)
            floor_nm = isqrt(squared)
            expected_nm = floor_nm + (floor_nm * floor_nm < squared)
            assert match is not None and nanometres(match.group(1)) == expected_nm
            assert f"port {RACK_SWITCH}/{port} in rack site/row/rack" in row["rejection"]

    terminal, = evidence["selected_ports"]
    start_row, = evidence["selected_placements"]
    selected = (terminal["terminal"], start_row["start_u"])
    prove(selected)
    assert selected == winner


def run(scratch: Path) -> int:
    scratch.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="authored-choice-", dir=scratch))
    binary = Path(os.environ["COMPUTWIN_BIN"]).resolve(strict=True)
    a, b = ROUTES
    short, long, _ = STOCKS
    cases = (
        Case("route-first", (ROUTE, STOCK), (b, a), (short, long), STOCKS[:2], (b, long)),
        Case("reverse-route", (ROUTE, STOCK), (a, b), (short, long), STOCKS[:2], (a, short)),
        Case("stock-first", (STOCK, ROUTE), (b, a), (short, long), STOCKS[:2], (a, short)),
        Case("canonical-tie", (ROUTE, STOCK), (b, a), (short,), STOCKS, (b, long), tied=True),
    )
    print(f"Authored-choice fixtures: {work}", flush=True)
    for case in cases:
        verify_case(binary, work, case)
    verify_bad_stock(binary, work)
    rack_cases = (
        ("rack-first", (RACK_OBJECTIVE, PORT_OBJECTIVE), ("p1", 1)),
        ("port-first", (PORT_OBJECTIVE, RACK_OBJECTIVE), ("p0", 3)),
    )
    for case in rack_cases:
        rack_pool_case(binary, work, *case)
    count = len(cases) + len(rack_cases)
    print(f"Authored choices: {count} checked sources and {2 * count} detached inputs, "
          "one rejected source and two oracle controls", flush=True)
    return count


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scratch", type=Path, required=True)
    run(parser.parse_args().scratch)


if __name__ == "__main__":
    main()
