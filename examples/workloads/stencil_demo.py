"""Run a machine-informed stencil and summarize the checked result.

Requires the installed computwin-topology package. Physical affinity is unbound.
"""
import argparse
import json
from computwin_topology import load_machine
from examples.workloads import plan_stencil, execute_stencil


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('machine', help='Portable NUMA facts or a native capture')
    parser.add_argument('--shape', nargs=3, type=int, default=[64, 8, 8])
    args = parser.parse_args()
    machine = load_machine(args.machine)
    plan = plan_stencil(machine, args.shape)
    result = execute_stencil(plan)
    print(json.dumps({
        'status': result['status'],
        'all_outputs_equal': result['all_outputs_equal'],
        'numerical_cases': result['numerical_cases'],
        'baseline_cross_socket_bytes': result['baseline_cross_socket_bytes'],
        'optimized_cross_socket_bytes': result['optimized_cross_socket_bytes'],
        'partition_to_domain': [p['configured_domain'] for p in plan['optimized']['placement']],
        'assignments_examined': plan['proof']['assignments_examined'],
        'physical_numa_binding': result['physical_numa_binding'],
    }, indent=2))


if __name__ == '__main__':
    main()
