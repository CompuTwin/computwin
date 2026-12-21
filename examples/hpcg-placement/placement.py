"""Reduce modeled cross-socket halo payload without changing HPCG's SpMV kernel."""
import argparse
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from examples.machine_models import placements
from storage import read_json


from examples.workloads.stencil import halo_edges, cross_socket_bytes, plan_stencil as optimize


def optimize_from_file(path, local_shape):
    return optimize(read_json(path), local_shape)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('capture', type=Path)
    parser.add_argument('--shape', type=int, nargs=3, default=[64, 8, 8])
    args = parser.parse_args()
    print(json.dumps(optimize_from_file(args.capture, args.shape), indent=2))


if __name__ == '__main__':
    main()
