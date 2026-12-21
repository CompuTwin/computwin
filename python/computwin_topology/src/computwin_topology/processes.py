"""Inspect and export saved machine facts without workload decisions."""
from .models import load_machine
from .storage import write_json


def inspect_machine(path):
    """Return the recorded facts, preserving missing/unknown values and provenance."""
    return load_machine(path)


def export_machine(path, output):
    """Atomically export facts; no hardware discovery or workload policy is applied."""
    facts = inspect_machine(path)
    write_json(output, facts)
    return facts
