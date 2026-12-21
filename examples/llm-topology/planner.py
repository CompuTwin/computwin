"""Topology-informed LLM plans. Memory numbers are estimates, never admission."""
import argparse
import json
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from examples.machine_models import known, topology
from storage import read_json


from examples.workloads.llm import parameter_counts, plan_llm as plan


def plan_from_files(capture_path, assumptions_path, model_path, mode, tp):
    return plan(read_json(capture_path), read_json(assumptions_path), read_json(model_path), mode, tp)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('capture', type=Path)
    parser.add_argument('--model', type=Path)
    parser.add_argument('--assumptions', type=Path, default=Path(__file__).with_name('configured-gpus.json'))
    parser.add_argument('--mode', choices=['training', 'inference'], required=True)
    parser.add_argument('--tp', type=int, help='Omit for the largest head-compatible domain-local grouping; not a throughput optimum')
    args = parser.parse_args()
    model_path = args.model or Path(__file__).with_name('model-70b.json' if args.mode == 'training' else 'model-405b.json')
    print(json.dumps(plan_from_files(args.capture, args.assumptions, model_path, args.mode, args.tp), indent=2))


if __name__ == '__main__':
    main()
