"""Query benchmark over a loaded SQLite or DuckDB snapshot database (RT-ARCH-815).

    python3 -B bench.py --engine sqlite|duckdb|duckdb_idx --db FILE [--out result.json]
                        [--threads N] [--readers 8] [--seconds 10] [--seed 815]

One process per engine and database: it evicts the file from the page cache, times the cold open
and first query, selects the same parameters on every engine (deterministic SQL, fixed seed),
runs the ten-query suite warm, then the concurrent readers. Every query returns a small
(count, checksum) so the results of the two engines can be compared for equality.
"""
import argparse
import json
import multiprocessing as mp
import os
import random
import sqlite3
import statistics
import sys
import threading
import time

ESP32 = ["specification_id", "footprint", "placement_x_mm", "placement_y_mm"]


def evict(path):
    """Drop the file's pages from the OS cache so the next open is disk-cold."""
    try:
        for p in (path, path + ".wal"):
            if os.path.exists(p):
                fd = os.open(p, os.O_RDONLY)
                os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
                os.close(fd)
        return True
    except (AttributeError, OSError):
        return False


class Db:
    def __init__(self, engine, path, threads):
        self.engine = engine
        self.path = path
        self.threads = threads
        if engine == "sqlite":
            self.con = sqlite3.connect(f"file:{path}?mode=ro", uri=True, check_same_thread=False)
            self.con.execute("PRAGMA cache_size=-1000000")
            self.con.execute("PRAGMA mmap_size=0")
        else:
            import duckdb

            self.con = duckdb.connect(path, read_only=True)
            self.con.execute(f"PRAGMA threads={threads}")

    def cursor(self):
        c = Db.__new__(Db)
        c.engine, c.path, c.threads = self.engine, self.path, self.threads
        if self.engine == "sqlite":
            c.con = sqlite3.connect(f"file:{self.path}?mode=ro", uri=True, check_same_thread=False)
            c.con.execute("PRAGMA cache_size=-250000")
        else:
            c.con = self.con.cursor()
        return c

    def all(self, sql, args=()):
        return self.con.execute(sql, args).fetchall()

    def one(self, sql, args=()):
        return self.con.execute(sql, args).fetchone()


def ids_literal(ids):
    return ",".join(str(i) for i in ids)


def pick_params(db, seed):
    rng = random.Random(seed)
    p = {}
    n = db.one("SELECT max(id) FROM entity")[0]
    p["entities"] = n
    kinds = db.all("SELECT kind, count(*) c FROM entity GROUP BY kind ORDER BY c DESC, kind")
    p["kind_counts"] = {k: c for k, c in kinds}
    big = kinds[0][0]
    p["big_kind"] = big
    props = db.all(
        "SELECT p.name, count(*) c FROM property p JOIN entity e ON e.id=p.entity_id "
        "WHERE e.kind=? AND p.name NOT IN ('producer_origin','stand_ins','omissions') "
        "GROUP BY p.name ORDER BY c DESC, p.name LIMIT 4", (big,))
    have = {r[0] for r in db.all(
        "SELECT DISTINCT p.name FROM property p JOIN entity e ON e.id=p.entity_id "
        "WHERE e.kind=? AND p.name IN (?,?,?,?)", (big, *ESP32))}
    p["bulk_props"] = ESP32 if have == set(ESP32) else [r[0] for r in props]
    while len(p["bulk_props"]) < 4:
        p["bulk_props"].append(p["bulk_props"][0])
    # esp32-shaped kind: the kind with the most rows that has all four properties
    row = db.one(
        "SELECT e.kind, count(*) c FROM entity e JOIN property p ON p.entity_id=e.id "
        "AND p.name='placement_x_mm' GROUP BY e.kind ORDER BY c DESC, e.kind LIMIT 1")
    p["esp32_kind"] = row[0] if row else None
    p["point_ids"] = sorted(rng.sample(range(1, n + 1), min(64, n)))
    # An entity is named by its (owner_path, label): a port's label is its bare name, which many
    # ports share, so a name alone is not an identity for internal ports and components.
    p["point_targets"] = [list(db.one("SELECT owner_path, label FROM entity WHERE id=?", (i,)))
                          for i in p["point_ids"]]
    p["point_labels"] = [t[1] for t in p["point_targets"]]
    # connection subjects: entities that have relations
    total_linked = db.one(
        "SELECT count(*) FROM entity WHERE n_relations>0 AND kind IN ('fabric_port','internal_port')")[0]
    p["linked_ids"] = []
    for _ in range(32 if total_linked else 0):
        row = db.one("SELECT id FROM entity WHERE n_relations>0 AND kind IN "
                     "('fabric_port','internal_port') ORDER BY id LIMIT 1 OFFSET ?",
                     (rng.randrange(total_linked),))
        p["linked_ids"].append(row[0])
    if not p["linked_ids"]:
        p["linked_ids"] = [p["point_ids"][0]]
    rack_count = db.one("SELECT count(*) FROM entity WHERE kind='rack'")[0]
    row = db.one("SELECT id, label FROM entity WHERE kind='rack' ORDER BY id LIMIT 1 OFFSET ?",
                 (rack_count // 2,)) if rack_count else db.one(
        "SELECT id, label FROM entity WHERE kind='device' ORDER BY id LIMIT 1")
    p["rack_id"], p["rack_label"] = row
    deep = db.one("SELECT id FROM entity WHERE kind IN ('internal_port','fabric_port') AND parent_id "
                  "IS NOT NULL ORDER BY id LIMIT 1 OFFSET ?",
                  (rng.randrange(max(1, p["kind_counts"].get("internal_port", 0)
                                     + p["kind_counts"].get("fabric_port", 0))),))
    p["deep_id"] = deep[0] if deep else p["point_ids"][0]
    halls = db.all("SELECT path FROM hierarchy WHERE kind='hall' ORDER BY path")
    scope = halls
    if not scope:
        for kind in ("row", "rack"):
            scope = db.all("SELECT path FROM hierarchy WHERE kind=? ORDER BY path", (kind,))
            if scope:
                break
    if scope:
        p["hall_path"] = scope[len(scope) // 2][0]
    else:
        p["hall_path"] = db.one("SELECT path FROM hierarchy WHERE parent_path IS NULL "
                                "ORDER BY path LIMIT 1")[0]
    p["halls"] = len(halls)
    # spec + property filter
    spec = db.one("SELECT value_json, count(*) c FROM property WHERE name='specification_id' "
                  "AND state='known' GROUP BY value_json ORDER BY c DESC, value_json LIMIT 1")
    p["spec_value"] = spec[0] if spec else '""'
    p["spec_count"] = spec[1] if spec else 0
    flt_sql = (
        "SELECT f.name, f.value_json, count(*) c FROM property s JOIN property f "
        "ON f.entity_id=s.entity_id WHERE s.name='specification_id' AND s.value_json=? "
        "AND f.name NOT IN ('specification_id','specification_sha256','hierarchy_ancestry',"
        "'producer_origin','stand_ins','omissions') AND f.state='known' "
        "GROUP BY f.name, f.value_json HAVING count(*) {op} ? "
        "ORDER BY c DESC, f.name, f.value_json LIMIT 1")
    flt = (db.one(flt_sql.format(op="<"), (p["spec_value"], p["spec_count"]))
           or db.one(flt_sql.format(op="<="), (p["spec_value"], p["spec_count"])))
    p["filter_name"], p["filter_value"] = (flt[0], flt[1]) if flt else ("node_kind", '""')
    p["evidence_ids"] = sorted(rng.sample(range(1, n + 1), min(1000, n)))
    # prefix: first characters of one label such that 10..50000 labels match
    label = p["point_labels"][len(p["point_labels"]) // 2]
    prefix = label
    for k in range(len(label), 0, -1):
        lo = label[:k]
        hi = lo[:-1] + chr(ord(lo[-1]) + 1)
        c = db.one("SELECT count(*) FROM entity WHERE label>=? AND label<?", (lo, hi))[0]
        if c >= 10:
            prefix = lo
            break
        prefix = lo
    p["prefix"] = prefix
    p["prefix_hi"] = prefix[:-1] + chr(ord(prefix[-1]) + 1)
    return p


def suite(p):
    """name -> (callable(db, i) -> (rows, checksum))."""
    big, bp = p["big_kind"], p["bulk_props"]

    def point(db, i):
        owner, label = p["point_targets"][i % len(p["point_targets"])]
        head = ("SELECT e.id, e.kind, e.label, e.owner_path, e.parent_id, e.evidence_id, "
                "p.name, p.state, p.value_json, p.unit, p.evidence_id FROM entity e "
                "LEFT JOIN property p ON p.entity_id=e.id WHERE e.label=? AND ")
        if owner is None:
            rows = db.all(head + "e.owner_path IS NULL", (label,))
        else:
            rows = db.all(head + "e.owner_path=?", (label, owner))
        return len(rows), len({r[0] for r in rows})

    def bulk(db, i):
        sql = ("SELECT count(*), sum(length(a.value_json)), sum(length(b.value_json)), "
               "sum(length(c.value_json)), sum(length(d.value_json)) FROM entity e "
               + "".join(f"LEFT JOIN property {t} ON {t}.entity_id=e.id AND {t}.name=? "
                         for t in "abcd") + "WHERE e.kind=?")
        r = db.one(sql, (*bp, big))
        return r[0], (r[1] or 0) + (r[2] or 0) + (r[3] or 0) + (r[4] or 0)

    def esp32(db, i):
        if not p["esp32_kind"]:
            return 0, 0
        sql = ("SELECT count(*), sum(length(a.value_json)), sum(length(b.value_json)), "
               "sum(length(c.value_json)), sum(length(d.value_json)) FROM entity e "
               + "".join(f"LEFT JOIN property {t} ON {t}.entity_id=e.id AND {t}.name=? "
                         for t in "abcd") + "WHERE e.kind=?")
        r = db.one(sql, (*ESP32, p["esp32_kind"]))
        return r[0], (r[1] or 0) + (r[2] or 0) + (r[3] or 0) + (r[4] or 0)

    def connections(db, i):
        eid = p["linked_ids"][i % len(p["linked_ids"])]
        rows = db.all(
            "SELECT r.id, r.kind, far.id, far.label, other.role FROM incidence me "
            "JOIN incidence other ON other.relation_id=me.relation_id AND other.entity_id<>me.entity_id "
            "JOIN relation r ON r.id=me.relation_id JOIN entity far ON far.id=other.entity_id "
            "WHERE me.entity_id=?", (eid,))
        return len(rows), sum(r[2] for r in rows)

    def subtree_rack(db, i):
        r = db.one(
            "WITH RECURSIVE t(id) AS (SELECT ? UNION ALL SELECT e.id FROM entity e "
            "JOIN t ON e.parent_id=t.id) SELECT count(*), sum(id) FROM t", (p["rack_id"],))
        return r[0], r[1] or 0

    def subtree_hall(db, i):
        r = db.one(
            "WITH RECURSIVE h(path) AS (SELECT ? UNION ALL SELECT c.path FROM hierarchy c "
            "JOIN h ON c.parent_path=h.path) SELECT count(*), sum(e.id) FROM h "
            "JOIN entity e ON e.owner_path=h.path", (p["hall_path"],))
        return r[0], r[1] or 0

    def ancestors(db, i):
        rows = db.all(
            "WITH RECURSIVE a(id, parent_id, depth) AS (SELECT id, parent_id, 0 FROM entity "
            "WHERE id=? UNION ALL SELECT e.id, e.parent_id, a.depth+1 FROM entity e "
            "JOIN a ON e.id=a.parent_id) SELECT a.id, e.kind, e.label, a.depth FROM a "
            "JOIN entity e ON e.id=a.id ORDER BY a.depth", (p["deep_id"],))
        hier = db.all(
            "WITH RECURSIVE h(path, parent_path) AS (SELECT path, parent_path FROM hierarchy "
            "WHERE path=(SELECT owner_path FROM entity WHERE id=?) UNION ALL "
            "SELECT c.path, c.parent_path FROM hierarchy c JOIN h ON c.path=h.parent_path) "
            "SELECT path FROM h", (p["deep_id"],))
        return len(rows) + len(hier), sum(r[0] for r in rows)

    def counts_hall(db, i):
        r = db.one(
            "SELECT count(*), sum(c), sum(length(hall)) FROM (WITH RECURSIVE d(hall, path) AS ("
            "SELECT path, path FROM hierarchy WHERE kind='hall' UNION ALL SELECT d.hall, c.path "
            "FROM hierarchy c JOIN d ON c.parent_path=d.path) SELECT d.hall, e.kind, count(*) c "
            "FROM d JOIN entity e ON e.owner_path=d.path GROUP BY d.hall, e.kind) x")
        return r[0], r[1] or 0

    def counts_row(db, i):
        r = db.one(
            "SELECT count(*), sum(c), sum(length(rw)) FROM (WITH RECURSIVE d(rw, path) AS ("
            "SELECT path, path FROM hierarchy WHERE kind='row' UNION ALL SELECT d.rw, c.path "
            "FROM hierarchy c JOIN d ON c.parent_path=d.path) SELECT d.rw, e.kind, count(*) c "
            "FROM d JOIN entity e ON e.owner_path=d.path GROUP BY d.rw, e.kind) x")
        return r[0], r[1] or 0

    def spec_join(db, i):
        r = db.one(
            "SELECT count(*), sum(e.id) FROM property s JOIN property f ON f.entity_id=s.entity_id "
            "JOIN entity e ON e.id=s.entity_id WHERE s.name='specification_id' AND s.value_json=? "
            "AND f.name=? AND f.value_json=?",
            (p["spec_value"], p["filter_name"], p["filter_value"]))
        return r[0], r[1] or 0

    def walk3(db, i):
        r = db.one(
            "WITH RECURSIVE w(entity_id, depth) AS (SELECT ?, 0 UNION SELECT o.entity_id, w.depth+1 "
            "FROM w JOIN incidence i ON i.entity_id=w.entity_id JOIN incidence o "
            "ON o.relation_id=i.relation_id AND o.entity_id<>i.entity_id WHERE w.depth<3) "
            "SELECT count(DISTINCT entity_id), sum(DISTINCT entity_id) FROM w", (p["linked_ids"][0],))
        return r[0], r[1] or 0

    def paging(db, i):
        after, pages, total = 0, 0, 0
        while True:
            rows = db.all("SELECT id, label FROM entity WHERE kind=? AND id>? ORDER BY id LIMIT 500",
                          (big, after))
            if not rows:
                return total, pages
            after = rows[-1][0]
            pages += 1
            total += len(rows)

    def evidence_join(db, i):
        r = db.one(
            "SELECT count(*), sum(length(v.source_refs_json)) FROM entity e JOIN evidence v "
            f"ON v.id=e.evidence_id WHERE e.id IN ({ids_literal(p['evidence_ids'])})")
        return r[0], r[1] or 0

    def evidence_props(db, i):
        r = db.one(
            "SELECT count(*), sum(length(v.source_refs_json)) FROM property pr JOIN evidence v "
            f"ON v.id=pr.evidence_id WHERE pr.entity_id IN ({ids_literal(p['evidence_ids'])})")
        return r[0], r[1] or 0

    def prefix(db, i):
        rows = db.all("SELECT id, label FROM entity WHERE label>=? AND label<? "
                      "ORDER BY label, id LIMIT 100", (p["prefix"], p["prefix_hi"]))
        return len(rows), sum(r[0] for r in rows)

    return [
        ("q1_point_inspect", point, 50, True),
        ("q2_bulk_4props_biggest_kind", bulk, 3, False),
        ("q2b_bulk_esp32_props", esp32, 3, False),
        ("q3_connections_far_names", connections, 50, True),
        ("q4a_subtree_rack", subtree_rack, 20, False),
        ("q4b_subtree_hall", subtree_hall, 5, False),
        ("q4c_ancestors_deep_port", ancestors, 50, False),
        ("q5a_counts_by_kind_per_hall", counts_hall, 3, False),
        ("q5b_counts_by_kind_per_row", counts_row, 3, False),
        ("q6_spec_with_property_filter", spec_join, 5, False),
        ("q7_walk_3_hops", walk3, 10, False),
        ("q8_keyset_paging_500", paging, 1, False),
        ("q9a_evidence_join_1000_entities", evidence_join, 20, False),
        ("q9b_evidence_join_1000_entities_props", evidence_props, 10, False),
        ("q10_name_prefix", prefix, 20, False),
    ]


QUERY_TIMEOUT = 900.0
SLOW_FIRST = 20.0


def timed_call(db, fn, i):
    """Run one query with a wall-clock limit; the engine is interrupted when it passes."""
    timer = threading.Timer(QUERY_TIMEOUT, lambda: db.con.interrupt())
    timer.start()
    t = time.perf_counter()
    try:
        result = fn(db, i)
    finally:
        timer.cancel()
    return result, time.perf_counter() - t


def run_query(db, fn, reps, varies, budget=60.0):
    try:
        result, first = timed_call(db, fn, 0)  # first execution: caches fill here
    except Exception as e:  # interrupted or failed: record it, do not stop the suite
        return {"error": f"{type(e).__name__}: {e}"[:300]}
    if first > SLOW_FIRST:
        return {"reps": 1, "first_s": first, "median_s": first, "p95_s": first, "min_s": first,
                "rows": result[0], "check": result[1], "single_run": True}
    times = []
    stop = time.perf_counter() + budget
    for i in range(reps):
        result, dt = timed_call(db, fn, i)
        times.append(dt)
        if time.perf_counter() > stop:
            break
    times_sorted = sorted(times)
    p95 = times_sorted[min(len(times_sorted) - 1, int(0.95 * len(times_sorted)))]
    return {"reps": len(times), "first_s": first, "median_s": statistics.median(times),
            "p95_s": p95, "min_s": times_sorted[0], "rows": result[0], "check": result[1]}


def mix_worker(engine, path, threads, p, seconds, seed, out):
    """Point-lookup mix: inspect-by-name, connections, ancestors; counts queries finished."""
    db = Db(engine, path, 1)
    fns = {name: fn for name, fn, _, _ in suite(p)}
    mix = [fns["q1_point_inspect"], fns["q3_connections_far_names"], fns["q4c_ancestors_deep_port"]]
    rng = random.Random(seed)
    done, end = 0, time.perf_counter() + seconds
    while time.perf_counter() < end:
        mix[rng.randrange(3)](db, rng.randrange(1 << 30))
        done += 1
    out.put(done)


def thread_mix(db, p, readers, seconds):
    fns = {name: fn for name, fn, _, _ in suite(p)}
    mix = [fns["q1_point_inspect"], fns["q3_connections_far_names"], fns["q4c_ancestors_deep_port"]]
    counts = [0] * readers
    end = time.perf_counter() + seconds
    curs = [db.cursor() for _ in range(readers)]

    def work(k):
        rng = random.Random(k)
        while time.perf_counter() < end:
            mix[rng.randrange(3)](curs[k], rng.randrange(1 << 30))
            counts[k] += 1

    ts = [threading.Thread(target=work, args=(k,)) for k in range(readers)]
    t0 = time.perf_counter()
    for t in ts:
        t.start()
    for t in ts:
        t.join()
    return sum(counts), time.perf_counter() - t0


def proc_mix(engine, path, threads, p, readers, seconds):
    ctx = mp.get_context("spawn")
    q = ctx.Queue()
    ps = [ctx.Process(target=mix_worker, args=(engine, path, threads, p, seconds, k, q))
          for k in range(readers)]
    t0 = time.perf_counter()
    for x in ps:
        x.start()
    total = sum(q.get() for _ in ps)
    for x in ps:
        x.join()
    return total, time.perf_counter() - t0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--engine", required=True, choices=["sqlite", "duckdb", "duckdb_idx"])
    ap.add_argument("--db", required=True)
    ap.add_argument("--out")
    ap.add_argument("--threads", type=int, default=os.cpu_count() or 4)
    ap.add_argument("--readers", type=int, default=8)
    ap.add_argument("--seconds", type=float, default=10)
    ap.add_argument("--seed", type=int, default=815)
    ap.add_argument("--only", help="comma-separated query name prefixes")
    args = ap.parse_args()
    engine = "sqlite" if args.engine == "sqlite" else "duckdb"
    result = {"engine": args.engine, "db": args.db, "threads": args.threads}
    result["cache_evicted"] = evict(args.db)
    t = time.perf_counter()
    db = Db(engine, args.db, args.threads)
    result["cold_open_s"] = time.perf_counter() - t
    t = time.perf_counter()
    first = db.one("SELECT e.id, e.label FROM entity e WHERE e.label=(SELECT label FROM entity "
                   "WHERE id=(SELECT max(id)/2 FROM entity))")
    result["first_query_s"] = time.perf_counter() - t
    t = time.perf_counter()
    p = pick_params(db, args.seed)
    result["param_selection_s"] = time.perf_counter() - t
    result["params"] = {k: v for k, v in p.items()
                        if k not in ("point_ids", "point_labels", "point_targets", "evidence_ids", "linked_ids")}
    queries = {}
    only = args.only.split(",") if args.only else None
    for name, fn, reps, varies in suite(p):
        if only and not any(name.startswith(o) for o in only):
            continue
        if name == "q2b_bulk_esp32_props" and not p["esp32_kind"]:
            continue
        queries[name] = run_query(db, fn, reps, varies)
        r = queries[name]
        print(f"{args.engine} {name}: " + (r["error"] if "error" in r else
              f"first {r['first_s']*1000:.1f} ms median {r['median_s']*1000:.2f} ms "
              f"p95 {r['p95_s']*1000:.2f} ms rows={r['rows']}"), file=sys.stderr, flush=True)
    result["queries"] = queries
    if not only:
        n, s = thread_mix(db, p, args.readers, args.seconds)
        result["readers_threads"] = {"readers": args.readers, "queries": n, "seconds": s,
                                     "qps": n / s}
        n, s = proc_mix(engine, args.db, args.threads, p, args.readers, args.seconds)
        result["readers_procs"] = {"readers": args.readers, "queries": n, "seconds": s,
                                   "qps": n / s}
        # single reader baseline for scaling
        n, s = thread_mix(db, p, 1, min(args.seconds, 5))
        result["reader_single"] = {"queries": n, "seconds": s, "qps": n / s}
        print(f"{args.engine} readers: threads {result['readers_threads']['qps']:.0f} qps, "
              f"procs {result['readers_procs']['qps']:.0f} qps, single "
              f"{result['reader_single']['qps']:.0f} qps", file=sys.stderr)
    import resource
    rss = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    result["peak_rss_bytes"] = rss if sys.platform == "darwin" else rss * 1024
    if args.out:
        with open(args.out, "w") as f:
            json.dump(result, f, indent=1)
    else:
        print(json.dumps(result, indent=1))


if __name__ == "__main__":
    main()
