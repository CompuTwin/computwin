"""Run a command, write wall seconds and peak RSS of the child to a JSON file.

    python3 -B timed.py OUT.json [--extra key=value]... -- COMMAND ARGS...
"""
import json
import resource
import subprocess
import sys
import time


def main():
    out = sys.argv[1]
    rest = sys.argv[2:]
    extra = {}
    while rest and rest[0] == "--extra":
        k, v = rest[1].split("=", 1)
        extra[k] = v
        rest = rest[2:]
    assert rest[0] == "--"
    started = time.perf_counter()
    code = subprocess.call(rest[1:])
    rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    stats = {"wall_seconds": round(time.perf_counter() - started, 1),
             "peak_bytes": rss if sys.platform == "darwin" else rss * 1024,
             "exit_code": code, **extra}
    with open(out, "w") as f:
        json.dump(stats, f)
    sys.exit(code)


if __name__ == "__main__":
    main()
