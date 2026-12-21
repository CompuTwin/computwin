#!/usr/bin/env python3
"""Check the current sealed development models against independent oracles.

This entry point delegates to the native integration test, which checks all
three fixture hashes and exact materialized facts. It does not rebuild models
from their Verilog sources; see the fixture README for that limitation.
"""

import argparse
from pathlib import Path
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]


def main():
    argparse.ArgumentParser(description=__doc__).parse_args()
    command = [
        "cargo", "test", "--locked", "-p", "fabric-dev-context", "--test", "integration",
        "resolution::full_system_model_materialization_matches_all_three_independent_oracles",
        "--", "--exact",
    ]
    result = subprocess.run(command, cwd=ROOT, check=False, text=True, capture_output=True)
    sys.stdout.write(result.stdout)
    sys.stderr.write(result.stderr)
    if result.returncode:
        return result.returncode
    if "test result: ok. 1 passed; 0 failed;" not in result.stdout:
        print("FAIL: expected exactly one native fixture oracle to run", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
