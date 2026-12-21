"""Machine-data CLI. Workload examples have their own entry point."""
import argparse
import json
import sys
from .models import UnsupportedDefinition
from .processes import inspect_machine, export_machine


def main():
    parser = argparse.ArgumentParser(description='Inspect or export configured machine facts. Missing facts remain unknown.')
    parser.add_argument('operation', choices=['inspect', 'export'])
    parser.add_argument('machine', help='Saved machine capture or portable NUMA facts')
    parser.add_argument('-o', '--output', help='Destination JSON (required for export)')
    args = parser.parse_args()
    try:
        if args.operation == 'export':
            if not args.output:
                raise ValueError('export requires --output')
            result = export_machine(args.machine, args.output)
        else:
            if args.output:
                raise ValueError('--output is only valid for export')
            result = inspect_machine(args.machine)
        print(json.dumps(result, indent=2, allow_nan=False))
        return 0
    except UnsupportedDefinition as error:
        print(json.dumps({'status': 'unsupported', 'reason': str(error)}))
        return 2
    except (ValueError, KeyError, OSError) as error:
        print(json.dumps({'status': 'unavailable', 'error': str(error)}), file=sys.stderr)
        return 1
