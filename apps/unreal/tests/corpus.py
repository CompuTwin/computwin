"""Exercise the viewer's scoped API on real examples and record pages for Unreal."""

import argparse
from collections import deque
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import gzip
import json
from pathlib import Path
import subprocess
import tempfile
import time
from urllib.parse import urlencode
from urllib.request import urlopen

DESIGNS = Path("examples/designs")
CONNECTIONS = {"internal_link", "shared_bus", "cable"}
WINDOW = 96


@contextmanager
def backend(cli, design, threads, timeout):
    with tempfile.TemporaryDirectory() as scratch:
        session = Path(scratch) / "session.json"
        args = [cli, "view", DESIGNS / design / "design.v", "--threads", str(threads),
                "--no-open", "--exit-on-stdin-close", "--session-file", session,
                "--idle-timeout", "0", "--port", "0"]
        with tempfile.TemporaryFile() as log, subprocess.Popen(
                args, stdin=subprocess.PIPE, stdout=log, stderr=log) as proc:
            try:
                deadline = time.monotonic() + timeout
                while not session.exists():
                    if proc.poll() is not None:
                        log.seek(0)
                        raise RuntimeError(log.read().decode(errors="replace")[-1600:])
                    if time.monotonic() > deadline:
                        raise TimeoutError("viewer startup timed out")
                    time.sleep(.05)
                yield json.loads(session.read_text())["api_url"]
            finally:
                proc.stdin.close()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()


def layout(api, scope, cursor="", interior=True):
    query = {"limit": 256, "scope": scope}
    if interior:
        query["interior"] = "true"
    if cursor:
        query["cursor"] = cursor
    with urlopen(api + "/api/layout?" + urlencode(query), timeout=30) as response:
        page = json.load(response)
    if (page["format"], page["units"], page["scope"]) != ("computwin.viewer-layout.v1", "m", scope):
        raise ValueError(f"wrong layout for {scope!r}")
    return page


def branches(doc):
    for run in doc["runs"]:
        if int(run["below"]) or run["kind"] not in CONNECTIONS:
            yield run


def background(api, doc, offsets, children, cursor):
    """Record concrete diagram rows, auto-opened racks and enclosing cabinets."""
    replies = {}

    def fetch(address):
        if address not in replies:
            replies[address] = layout(api, address, interior=False)
        return replies[address]

    def visible(page, offset, main):
        racks = []
        for run in branches(page):
            rows = page["terms"][run["term"]]["records"]
            concrete = any(row.get("position_kind") == "diagram"
                           for kind, family in rows.items()
                           if kind != "racks" or not run.get("diagram_frame")
                           for row in family)
            for i in range(max(0, offset), min(run["count"], offset + WINDOW)):
                address = run["address"].replace("{}", str(run["first"] + i))
                if concrete:
                    fetch(address)
                if run["kind"] == "rack":
                    racks.append(address)
            offset -= run["count"]
            if offset <= -WINDOW:
                break
        if main and not cursor and children <= WINDOW and len(racks) == 1:
            visible(fetch(racks[0]), 0, False)

    for offset in offsets:
        visible(doc, offset, True)
    chain = doc["interior"]["chain"]
    if chain and chain[-1]["kind"] == "rack" and not doc["records"]["racks"]:
        fetch(chain[-2]["address"] if len(chain) > 1 else "")
    return replies


def walk(api, output):
    # A term key includes the placement context. Revisit at each new depth,
    # and open the far end of a repeated run without expanding all its copies.
    todo = deque([((), None, True)])
    seen = set()
    kinds = set()
    sizes = {}
    longest = ()
    pages = windows = scopes = 0
    with gzip.open(output, "wt", encoding="utf-8", compresslevel=2) as stream:
        while todo:
            chain, expected, expand = todo.popleft()
            scope = chain[-1] if chain else ""
            try:
                doc = layout(api, scope)
                actual = tuple(row["address"] for row in doc["interior"]["chain"])
                if actual != chain:
                    raise ValueError(f"breadcrumb mismatch {actual} != {chain}")
                if len(chain) > len(longest):
                    longest = chain
                scopes += 1
                total = sum(r["count"] * (1 + int(r["below"])) for r in doc["runs"])
                if total != int(doc["counts"]["instances"]):
                    raise ValueError(f"runs cover {total} of {doc['counts']['instances']} instances")
                if expected is not None and expected != total:
                    raise ValueError(f"expected {expected} descendants, got {total}")
                if not chain:
                    sizes = doc["counts"]
                targets = {}
                bounds = {}
                children = 0
                for run in branches(doc):
                    count, below = run["count"], int(run["below"])
                    if run["term"] not in doc["terms"] or count < 1:
                        raise ValueError(f"invalid child template {run['term']}")
                    key = (len(chain), run["term"], run["kind"])
                    if expand and key not in seen:
                        # The API can split a generated array into singleton runs.
                        first = run["address"].replace("{}", str(run["first"]))
                        last = run["address"].replace("{}", str(run["first"] + count - 1))
                        pair = bounds.setdefault(key, [(children, first, below), None])
                        pair[1] = (children + count - 1, last, below)
                    children += count
                for key, pair in bounds.items():
                    seen.add(key)
                    for index, child, below in pair:
                        if index not in targets:
                            targets[index] = child
                            todo.append((chain + (child,), below, index == pair[0][0]))
                # Also check the first and last window even for a repeated term.
                offsets = {0, *(i // WINDOW * WINDOW for i in targets)}
                if children > WINDOW:
                    offsets.update((WINDOW, (children - 1) // WINDOW * WINDOW))
                cursor = ""
                cursors = set()
                while True:
                    pages += 1
                    windows += len(offsets)
                    case = {"doc": doc, "cursor": cursor, "offsets": sorted(offsets),
                            "children": children, "aux": background(api, doc, offsets, children, cursor),
                            "targets": [{"index": i, "id": name} for i, name in targets.items()]}
                    stream.write(json.dumps(case, separators=(",", ":")) + "\n")
                    cursor = doc["page"]["next_cursor"]
                    if not cursor:
                        break
                    if cursor in cursors:
                        raise ValueError("record cursor loop")
                    cursors.add(cursor)
                    doc = layout(api, scope, cursor)
                if chain:
                    kinds.add(doc["interior"]["chain"][-1]["kind"] or "assembly")
            except Exception as error:
                raise RuntimeError(f"scope {scope!r}: {error}") from error
    missing = set(sizes) - kinds - CONNECTIONS - {"instances"}
    if missing:
        raise ValueError(f"missed modeled kinds: {sorted(missing)}")
    return dict(scopes=scopes, pages=pages, windows=windows, depth=len(longest),
                longest=longest, kinds=sorted(kinds), counts=sizes)


def run(args, design, expected):
    start = time.monotonic()
    name = design.replace("/", "--")
    data = {"design": design}
    try:
        with backend(args.cli, design, args.threads, args.timeout) as api:
            if design in expected:
                raise ValueError("the viewer admitted a known invalid design")
            data.update(walk(api, args.out / (name + ".jsonl.gz")))
        data["status"] = "pass"
    except Exception as error:
        data["error"] = str(error)
        data["status"] = "failed"
        failure = expected.get(design)
        if (failure and f"[{failure['check_name']}]" in str(error)
                and f"{failure['uncovered_compute_ports']} compute NICs" in str(error)):
            data["status"] = "expected rejection"
    data["seconds"] = round(time.monotonic() - start, 2)
    (args.out / (name + ".json")).write_text(json.dumps(data, indent=2) + "\n")
    print(design, data["status"], data.get("scopes", "-"), data.get("depth", "-"),
          data["seconds"], data.get("error", "")[:160], flush=True)
    return data["status"] != "failed"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("designs", nargs="*", help="example names, default all (cluster job)")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cli", type=Path, default=Path("target/release/computwin"))
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--jobs", type=int, default=1)
    parser.add_argument("--timeout", type=int, default=1800)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    expected = json.loads((DESIGNS / "validation-outcomes.json").read_text())["expected_failures"]
    designs = args.designs or sorted(p.parent.relative_to(DESIGNS).as_posix()
                                    for p in DESIGNS.rglob("design.json"))
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        results = list(pool.map(lambda d: run(args, d, expected), designs))
    return 0 if all(results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
