"""CLI service: parse requests and serialize public use-case outcomes."""
import argparse
import json
import sys
from computwin_topology.models import UnsupportedDefinition
from .processes import infer_from_file, inspect_machine, launch_from_file, stencil_from_file


def _port_overrides(values):
    result = {}
    for value in values:
        try:
            replica, port = (int(part) for part in value.split('='))
        except ValueError as error:
            raise ValueError('--port needs REPLICA=PORT integers') from error
        if replica in result:
            raise ValueError(f'Duplicate --port override for replica {replica}')
        result[replica] = port
    return result


def main():
    parser = argparse.ArgumentParser(
        description='Inspect configured machine facts, plan a stencil, plan LLM placement, or print launch commands')
    parser.add_argument('operation', choices=['inspect', 'plan', 'run', 'infer', 'launch'])
    parser.add_argument('machine', help='Saved native capture, portable NUMA fact view, or launch mapping')
    parser.add_argument('--shape', nargs=3, type=int, default=[64, 8, 8], metavar=('X', 'Y', 'Z'))
    parser.add_argument('--mode', choices=['training', 'inference'], help='Required for infer')
    parser.add_argument('--model', help='Decoder description JSON for infer, or the server model path for launch')
    parser.add_argument('--assumptions', help='Estimate inputs such as gpu_memory_bytes. They are not machine facts')
    parser.add_argument('--tp', type=int, help='Tensor-parallel degree. Omit to select the largest degree that fits one connected domain')
    parser.add_argument('--launch-map', help='Write the launch mapping when infer returns a planned result')
    parser.add_argument('--mapping', help='Write the stencil mapping when plan returns a planned result')
    parser.add_argument('--base-port', type=int, default=8000, help='First per-host server port for launch recipes (default: 8000)')
    parser.add_argument('--port', action='append', default=[], metavar='REPLICA=PORT',
                        help='Override a replica port; repeat for other replicas')
    args = parser.parse_args()
    try:
        if args.operation == 'launch':
            if not args.model:
                raise ValueError('launch requires --model')
            result = launch_from_file(args.machine, args.model, base_port=args.base_port,
                                      ports=_port_overrides(args.port))
        elif args.operation == 'infer':
            if not args.mode or not args.model:
                raise ValueError('infer requires --mode and --model')
            result = infer_from_file(args.machine, args.model, args.mode, args.assumptions, args.tp, args.launch_map)
        elif args.operation == 'inspect':
            result = inspect_machine(args.machine)
        else:
            result = stencil_from_file(args.machine, args.shape, execute=args.operation == 'run',
                                        mapping_path=args.mapping)
        print(json.dumps(result, indent=2))
        return 2 if result.get('status') == 'unsupported' else 0
    except UnsupportedDefinition as error:
        print(json.dumps({'status': 'unsupported', 'reason': str(error)}))
        return 2
    except (ValueError, KeyError, OSError, RuntimeError) as error:
        print(json.dumps({'status': 'unavailable', 'error': str(error)}), file=sys.stderr)
        return 1
