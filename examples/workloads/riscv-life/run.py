"""Execute every discovered 128-core chip with generation barriers and scalar checks."""
import argparse
from dataclasses import asdict
import json
import math
import os
from pathlib import Path
import tempfile

from discovery import discover_capture
from execution import LifeRun
from rv32 import BACKEND_VERSION
from placement import plan


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--capture', type=Path, required=True,
                        help='native capture produced by cli_capture.py or capture.mjs')
    parser.add_argument('--declared-cuts', type=Path, help='JSON array of exact absent cable endpoint pairs')
    parser.add_argument('--firmware', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--generations', type=int, default=3)
    parser.add_argument('--width', type=int)
    parser.add_argument('--height', type=int)
    parser.add_argument('--grid', type=Path, help='optional JSON rectangular binary array')
    parser.add_argument('--instruction-budget', type=int, default=10000000,
                        help='per chip per generation, functional instructions not cycles')
    args = parser.parse_args()
    if args.generations < 1 or args.instruction_budget < 1:
        parser.error('generations and instruction budget must be positive')
    if bool(args.width is not None) != bool(args.height is not None):
        parser.error('width and height must be supplied together')
    if args.grid and args.width is not None:
        parser.error('choose grid or dimensions')
    if args.output.exists():
        raise FileExistsError(args.output)
    declared_cuts = json.loads(args.declared_cuts.read_text()) if args.declared_cuts else []
    inventory = discover_capture(json.loads(args.capture.read_text()), declared_cuts=declared_cuts)
    if args.grid:
        grid = json.loads(args.grid.read_text())
    else:
        count = len(inventory.chips)
        columns = max(d for d in range(1, math.isqrt(count) + 1) if count % d == 0)
        nx = max(c.x for c in inventory.chips[0].cores) + 1
        ny = max(c.y for c in inventory.chips[0].cores) + 1
        width = args.width if args.width is not None else columns * nx * 3
        height = args.height if args.height is not None else count // columns * ny * 3
        if width < 1 or height < 1:
            parser.error('grid dimensions must be positive')
        plan(inventory, width, height)  # Capacity admission precedes host allocation.
        grid = [[int((x * 17 + y * 31) % 13 < 4) for x in range(width)] for y in range(height)]
    run = LifeRun(inventory, args.firmware, grid)
    result = {'format': 'computwin.riscv-life-run.v1', 'execution': 'functional RV32I firmware', 'backend_version': BACKEND_VERSION,
              'source': json.loads(inventory.source_json), 'snapshot': json.loads(inventory.snapshot_json),
              'authority': json.loads(inventory.authority_json),
              'execution_profile_sha256': inventory.execution_profile_sha256,
              'chip_contract_sha256': inventory.chip_contract_sha256,
              'specification_hashes': dict(inventory.specification_hashes),
              'firmware_sha256': run.firmware_sha256,
              'declared_cuts': declared_cuts,
              'switches': [asdict(switch) for switch in inventory.switches],
              'chips': [asdict(chip) for chip in inventory.chips],
              'transport_edges': [asdict(edge) for edge in inventory.edges],
              'tiles': [asdict(tile) for tile in run.tiles], 'initial_grid': grid, 'generations': []}
    # Publish only a complete run. Temporary output is owned and removed on
    # failure; no partial-success file can be mistaken for completed evidence.
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.life-run-', dir=args.output.parent) as temporary:
        for _ in range(args.generations):
            generation = run.step(instruction_budget=args.instruction_budget)
            result['generations'].append(generation)
            print(json.dumps({'generation': generation['generation'], 'correctness': generation['correctness'],
                              'chips': len(run.chips), 'cores': len(run.tiles),
                              'cross_boundary_cells': generation['cross_boundary_cells']}), flush=True)
        path = Path(temporary) / 'result.json'
        path.write_text(json.dumps(result, separators=(',', ':')) + '\n')
        # Exclusive creation protects any output published concurrently.
        os.link(path, args.output)
    print(json.dumps({'result': str(args.output), 'generations': run.generation, 'correctness': 'exact'}))


if __name__ == '__main__':
    main()
