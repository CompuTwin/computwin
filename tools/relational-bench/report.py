"""Markdown tables from a results directory (RT-ARCH-815).

    python3 -B report.py RESULTS_DIR [embed-cost.json]
    python3 -B report.py --summary RESULTS_DIR [RESULTS_DIR ...]   (one table across all cases)

RESULTS_DIR holds one subdirectory per case with build.json, export.json, load_<engine>.json
and bench_<engine>.json. Also checks that every engine returned the same (rows, checksum) for
every query, and says so.
"""
import glob
import json
import os
import sys

ENGINES = ["sqlite", "duckdb", "duckdb_idx"]


def load(path):
    try:
        with open(path) as f:
            return json.load(f)
    except (OSError, ValueError):
        return None


def gb(n):
    return f"{n / 2**30:.2f} GiB" if n >= 2**30 else f"{n / 2**20:.0f} MiB"


def ms(s):
    if s is None:
        return "-"
    return f"{s * 1000:.2f}" if s < 1 else f"{s:.2f} s" if s < 100 else f"{s:.0f} s"


def case_report(d):
    name = os.path.basename(d)
    out = [f"### {name}", ""]
    build, export = load(f"{d}/build.json"), load(f"{d}/export.json")
    if build and build.get("exit_code"):
        err = ""
        try:
            lines = [l for l in open(f"{d}/build.err").read().splitlines() if l.startswith("Error")]
            err = lines[-1][:400] if lines else ""
        except OSError:
            pass
        out.append(f"Build failed after {build.get('wall_seconds', '?')} s, peak "
                   f"{gb(build.get('peak_bytes', 0))} RSS. Parameters: `{build.get('parameters', '')}`. "
                   f"{err}")
        return "\n".join(out) + "\n"
    if build:
        out.append(f"Build: {build.get('wall_seconds', '?')} s wall, peak "
                   f"{gb(build.get('peak_bytes', 0))} RSS, graph {gb(build.get('graph_bytes', 0))}. "
                   f"Parameters: `{build.get('parameters', '')}`.")
    if export:
        t = export["tables"]
        out += ["", f"Export: {export['total_seconds']:.0f} s total "
                f"(open {export['open_seconds']:.1f} s, relations {export['relation_seconds']:.0f} s, "
                f"entities {export['entity_seconds']:.0f} s, {export['threads']} threads); "
                f"export peak RSS {gb(export.get('peak_bytes', 0))}.", "",
                "| table | rows | CSV size |", "| --- | ---: | ---: |"]
        for k, v in t.items():
            out.append(f"| {k} | {v['rows']:,} | {gb(v['csv_bytes'])} |")
        out.append(f"| total | | {gb(sum(v['csv_bytes'] for v in t.values()))} |")
    loads = {e: load(f"{d}/load_{e}.json") for e in ENGINES}
    loads = {e: v for e, v in loads.items() if v}
    if loads:
        out += ["", "Load (fast bulk path of each engine)", "",
                "| engine | load s (data) | index s | total s | DB size | peak RSS |",
                "| --- | ---: | ---: | ---: | ---: | ---: |"]
        for e, v in loads.items():
            out.append(f"| {e} | {v['data_seconds']:.0f} | {v['index_seconds']:.0f} | "
                       f"{v['total_seconds']:.0f} | {gb(v['db_bytes'])} | {gb(v['peak_rss_bytes'])} |")
    benches = {e: load(f"{d}/bench_{e}.json") for e in ENGINES}
    benches = {e: v for e, v in benches.items() if v}
    if benches:
        out += ["", "Cold open and first query in ms, or s where marked; concurrency in queries per second", "",
                "| engine | page cache evicted | cold open | first query | 8 readers, threads (q/s) "
                "| 8 readers, processes (q/s) | 1 reader (q/s) | bench peak RSS |",
                "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |"]
        for e, v in benches.items():
            out.append(
                f"| {e} | {v['cache_evicted']} | {ms(v['cold_open_s'])} | {ms(v['first_query_s'])} | "
                f"{v.get('readers_threads', {}).get('qps', 0):.0f} | "
                f"{v.get('readers_procs', {}).get('qps', 0):.0f} | "
                f"{v.get('reader_single', {}).get('qps', 0):.0f} | {gb(v['peak_rss_bytes'])} |")
        names = list(next(iter(benches.values()))["queries"])
        out += ["", "Warm query latency, median / p95 (ms, or s where marked)", "",
                "| query | rows | " + " | ".join(benches) + " |",
                "| --- | ---: | " + " | ".join("---:" for _ in benches) + " |"]
        for q in names:
            cells, rows = [], ""
            for e, v in benches.items():
                r = v["queries"].get(q)
                if r and "error" in r:
                    cells.append("error")
                elif r:
                    cells.append(f"{ms(r['median_s'])} / {ms(r['p95_s'])}")
                    rows = f"{r['rows']:,}"
                else:
                    cells.append("-")
            out.append(f"| {q} | {rows} | " + " | ".join(cells) + " |")
        bad = []
        for q in names:
            seen = {(v["queries"][q]["rows"], v["queries"][q]["check"])
                    for v in benches.values() if q in v["queries"] and "error" not in v["queries"][q]}
            if len(seen) > 1:
                bad.append(q)
        out += ["", "Cross-engine result check: " + ("MISMATCH in " + ", ".join(bad) if bad
                                                      else "every query returned identical (rows, checksum) on all engines.")]
        p = next(iter(benches.values()))["params"]
        out += ["", f"Parameters chosen: biggest kind `{p['big_kind']}` ({p['kind_counts'][p['big_kind']]:,} "
                f"entities), bulk properties {p['bulk_props']}, esp32-shaped kind `{p['esp32_kind']}`, "
                f"{p['halls']} halls, spec filter `{p['spec_value']}` x `{p['filter_name']}`="
                f"`{p['filter_value']}`, prefix `{p['prefix']}`."]
    return "\n".join(out) + "\n"


def summary(roots):
    """One table across cases: scale, load, size and the median latency of every query."""
    cases = []
    for root in roots:
        for d in sorted(glob.glob(f"{root}/*/")):
            export, sq, dk = (load(f"{d}export.json"), load(f"{d}bench_sqlite.json"),
                              load(f"{d}bench_duckdb.json"))
            if export and sq and dk:
                cases.append((os.path.basename(d.rstrip("/")), export, d, sq, dk))
    cases.sort(key=lambda c: c[1]["tables"]["entity"]["rows"])
    names = [c[0] for c in cases]
    out = ["| (query rows: median ms, or s where marked) | " + " | ".join(names) + " |", "| --- | " + " | ".join("---:" for _ in names) + " |"]

    def row(label, fn):
        out.append(f"| {label} | " + " | ".join(fn(c) for c in cases) + " |")

    for table in ("entity", "property", "relation", "incidence", "evidence"):
        row(f"{table} rows", lambda c, t=table: f"{c[1]['tables'][t]['rows']:,}")
    row("CSV size", lambda c: gb(sum(v["csv_bytes"] for v in c[1]["tables"].values())))
    for e in ("sqlite", "duckdb", "duckdb_idx"):
        def cell(c, e=e, f=lambda v: v):
            v = load(f"{c[2]}load_{e}.json")
            return v and f(v)
        row(f"{e} DB size", lambda c, e=e: (lambda v: gb(v["db_bytes"]) if v else "-")(load(f"{c[2]}load_{e}.json")))
        row(f"{e} load s (data + index)", lambda c, e=e: (lambda v: f"{v['total_seconds']:.0f}" if v else "-")(load(f"{c[2]}load_{e}.json")))
    row("sqlite / duckdb cold open", lambda c: f"{ms(c[3]['cold_open_s'])} / {ms(c[4]['cold_open_s'])}")
    row("sqlite / duckdb first query", lambda c: f"{ms(c[3]['first_query_s'])} / {ms(c[4]['first_query_s'])}")
    row("8 readers q/s (processes) sqlite / duckdb",
        lambda c: f"{c[3]['readers_procs']['qps']:.0f} / {c[4]['readers_procs']['qps']:.0f}")
    qnames = list(cases[0][3]["queries"]) if cases else []
    for q in qnames:
        def f(c, q=q):
            a, b = c[3]["queries"].get(q), c[4]["queries"].get(q)
            fmt = lambda r: "-" if not r else ("error" if "error" in r else ms(r["median_s"]))
            return f"{fmt(a)} / {fmt(b)}"
        row(f"{q} median, sqlite / duckdb", f)
    print("\n".join(out))


def main():
    if sys.argv[1] == "--summary":
        return summary(sys.argv[2:])
    root = sys.argv[1]
    for d in sorted(glob.glob(f"{root}/*/")):
        print(case_report(d.rstrip("/")))
    if len(sys.argv) > 2:
        embed = load(sys.argv[2])
        if embed:
            print("### Embedding cost (scratch crate, clean release build)\n")
            print("| build | clean build s | stripped binary |\n| --- | ---: | ---: |")
            base = next((e for e in embed if e["feature"] == "baseline"), None)
            for e in embed:
                extra = (f" (+{(e['binary_bytes'] - base['binary_bytes']) / 2**20:.1f} MiB)"
                         if base and e is not base else "")
                print(f"| {e['feature']} | {e['build_seconds']:.0f} | "
                      f"{e['binary_bytes'] / 2**20:.2f} MiB{extra} |")


if __name__ == "__main__":
    main()
