"""Sequential file-based use cases for the example client CLI."""
from computwin_topology.models import load_machine
from computwin_topology.storage import read_json, write_json
from computwin_topology.topology import numa_facts
from .stencil import plan_stencil, stencil_mapping
from .execution import execute_stencil
from .llm import plan_llm
from .launch import launch_commands


def inspect_machine(path):
    return numa_facts(load_machine(path))


def stencil_from_file(path, shape, *, execute=False, mapping_path=None):
    machine = load_machine(path)
    plan = plan_stencil(machine, shape)
    result = execute_stencil(plan) if execute else None
    if mapping_path and plan.get('status') == 'planned':
        write_json(mapping_path, stencil_mapping(plan))
    if execute:
        return {'plan': plan, 'result': result}
    return plan


def infer_from_file(path, model_path, mode, assumptions_path=None, tp=None, launch_map_path=None):
    """Plan training or inference and optionally write the launch mapping a program reads."""
    assumptions = read_json(assumptions_path) if assumptions_path else {}
    plan = plan_llm(load_machine(path), assumptions, read_json(model_path), mode, tp)
    if launch_map_path and plan.get('status') == 'planned':
        write_json(launch_map_path, plan['launch_mapping'])
    return plan


def launch_from_file(path, model, *, base_port=8000, ports=None):
    """Read a launch mapping and return server commands. Nothing is executed."""
    return launch_commands(read_json(path), model, base_port=base_port, ports=ports)
