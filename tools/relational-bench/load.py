"""Bulk-load an exported table set into SQLite or DuckDB and report load cost (RT-ARCH-815).

    python3 -B load.py --engine sqlite|duckdb|duckdb_idx --csv EXPORT_DIR --db FILE [--threads N]

Prints one JSON object: per-table load seconds, index seconds, total, file bytes and the peak
RSS of this process (run one load per process so the peak is that engine's alone).
"""
import argparse
import csv
import json
import os
import resource
import sqlite3
import sys
import time

import schema

csv.field_size_limit(sys.maxsize)
NULL = "\\N"
ORDER = ["entity", "relation", "evidence", "hierarchy", "specification", "membership",
         "property", "incidence"]


def peak_rss_bytes():
    rss = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    return rss if sys.platform == "darwin" else rss * 1024


def file_bytes(path):
    return sum(os.path.getsize(p) for p in (path, path + ".wal", path + "-wal") if os.path.exists(p))


def load_sqlite(csv_dir, db, stats):
    for suffix in ("", "-wal", "-journal"):
        if os.path.exists(db + suffix):
            os.remove(db + suffix)
    con = sqlite3.connect(db, isolation_level=None)
    # Fastest bulk path available through the stdlib module: no journal, no fsync, one
    # transaction per table, big page cache, indexes after the data.
    con.executescript(
        "PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA page_size=8192;"
        "PRAGMA cache_size=-4000000; PRAGMA temp_store=FILE;"
    )
    for name in ORDER:
        columns = schema.TABLES[name]
        defs = []
        for column, sql_type, _ in columns:
            defs.append(f"{column} {sql_type}")
        pk = schema.SQLITE_PRIMARY_KEY[name]
        if name in schema.SQLITE_ROWID_TABLES:
            defs[0] = f"{columns[0][0]} INTEGER PRIMARY KEY"
            suffix = ""
        else:
            defs.append(f"PRIMARY KEY ({pk})")
            suffix = " WITHOUT ROWID"
        con.execute(f"CREATE TABLE {name} ({', '.join(defs)}){suffix}")
        marks = ",".join(f"NULLIF(?,'{NULL}')" for _ in columns)
        started = time.perf_counter()
        with open(os.path.join(csv_dir, name + ".csv"), newline="", encoding="utf-8") as f:
            reader = csv.reader(f)
            next(reader)
            con.execute("BEGIN")
            con.executemany(f"INSERT INTO {name} VALUES ({marks})", reader)
            con.execute("COMMIT")
        stats["tables"][name] = {"load_seconds": time.perf_counter() - started}
        print(f"sqlite loaded {name} {stats['tables'][name]['load_seconds']:.1f}s", file=sys.stderr)
    started = time.perf_counter()
    for statement in schema.SQLITE_INDEXES:
        t = time.perf_counter()
        con.execute(statement)
        stats["indexes"][statement.split()[2]] = time.perf_counter() - t
        print(f"sqlite {statement.split()[2]} {time.perf_counter() - t:.1f}s", file=sys.stderr)
    t = time.perf_counter()
    con.execute("ANALYZE")
    stats["analyze_seconds"] = time.perf_counter() - t
    stats["index_seconds"] = time.perf_counter() - started
    try:  # bytes per table and index, when SQLite was built with the dbstat virtual table
        stats["sqlite_bytes_by_object"] = dict(con.execute(
            "SELECT name, sum(pgsize) FROM dbstat GROUP BY name ORDER BY 2 DESC").fetchall())
    except sqlite3.OperationalError:
        pass
    con.close()


def load_duckdb(csv_dir, db, stats, threads, art):
    import duckdb

    for suffix in ("", ".wal"):
        if os.path.exists(db + suffix):
            os.remove(db + suffix)
    con = duckdb.connect(db)
    con.execute(f"PRAGMA threads={threads}")
    for name in ORDER:
        columns = schema.TABLES[name]
        con.execute(
            f"CREATE TABLE {name} ({', '.join(f'{c} {t}' for c, _, t in columns)})"
        )
        started = time.perf_counter()
        path = os.path.join(csv_dir, name + ".csv").replace("'", "''")
        # preserve_insertion_order keeps rows in file (id) order so zonemaps prune by id.
        con.execute(
            f"COPY {name} FROM '{path}' (FORMAT csv, HEADER true, NULLSTR '{NULL}', "
            f"QUOTE '\"', ESCAPE '\"', MAX_LINE_SIZE 268435456)"
        )
        stats["tables"][name] = {"load_seconds": time.perf_counter() - started}
        print(f"duckdb loaded {name} {stats['tables'][name]['load_seconds']:.1f}s", file=sys.stderr)
    started = time.perf_counter()
    if art:
        for statement in schema.DUCKDB_ART:
            t = time.perf_counter()
            con.execute(statement)
            stats["indexes"][statement.split()[2]] = time.perf_counter() - t
            print(f"duckdb {statement.split()[2]} {time.perf_counter() - t:.1f}s", file=sys.stderr)
    t = time.perf_counter()
    con.execute("CHECKPOINT")
    stats["checkpoint_seconds"] = time.perf_counter() - t
    stats["index_seconds"] = time.perf_counter() - started
    con.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--engine", required=True, choices=["sqlite", "duckdb", "duckdb_idx"])
    parser.add_argument("--csv", required=True)
    parser.add_argument("--db", required=True)
    parser.add_argument("--threads", type=int, default=os.cpu_count() or 4)
    args = parser.parse_args()
    stats = {"engine": args.engine, "tables": {}, "indexes": {}}
    started = time.perf_counter()
    if args.engine == "sqlite":
        load_sqlite(args.csv, args.db, stats)
    else:
        load_duckdb(args.csv, args.db, stats, args.threads, args.engine == "duckdb_idx")
    stats["total_seconds"] = time.perf_counter() - started
    stats["data_seconds"] = sum(t["load_seconds"] for t in stats["tables"].values())
    stats["db_bytes"] = file_bytes(args.db)
    stats["peak_rss_bytes"] = peak_rss_bytes()
    import duckdb  # noqa: F401  (version in the report)
    stats["duckdb_version"] = duckdb.__version__
    stats["sqlite_version"] = sqlite3.sqlite_version
    print(json.dumps(stats))


if __name__ == "__main__":
    main()
