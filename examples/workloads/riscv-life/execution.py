"""Model-driven Life orchestration; only RV32I firmware computes committed cells."""
from collections import defaultdict
import hashlib
import json
import struct

from firmware_images import load_images
from halo_transport import HaloExchange, RoutePlanner
from oracle import next_grid
from placement import plan
from rv32 import Chip


class LifeRun:
    def __init__(self, inventory, firmware, grid):
        if (not isinstance(grid, list) or not grid or not isinstance(grid[0], list)
                or not grid[0] or any(not isinstance(row, list) or len(row) != len(grid[0])
                                     or any(type(c) is not int or c not in (0, 1) for c in row)
                                     for row in grid)):
            raise ValueError('grid must be a nonempty rectangular array of binary cells')
        self.inventory = inventory
        self.height, self.width = len(grid), len(grid[0])
        self.tiles = plan(inventory, self.width, self.height)
        images = load_images(firmware)
        self.firmware_sha256 = tuple(hashlib.sha256(image).hexdigest() for image in images)
        self.chips = []
        for model in inventory.chips:
            chip = Chip(core_count=len(model.cores), bank_bytes=model.cores[0].capacity_bytes)
            chip.load_images(images)
            self.chips.append(chip)
        self.graph = defaultdict(set)
        core_components = {(chip.owner, core.component) for chip in inventory.chips for core in chip.cores}
        anchors = {chip.ingress_port for chip in inventory.chips}
        for edge in inventory.edges:
            # CPU mesh evidence remains in inventory. Host transport ends at the
            # package ingress and never uses the CPU mesh as a network bypass.
            if any(port not in anchors and port[0] == 'internal' and (port[1], port[2]) in core_components
                   for port in (edge.a, edge.b)):
                continue
            self.graph[edge.a].add(edge.b)
            self.graph[edge.b].add(edge.a)
        self.route_planner = RoutePlanner(self.graph, inventory.switches)
        self.grid = [row[:] for row in grid]
        self.generation = 0
        self.failed = False
        self.owners = {}
        for tile in self.tiles:
            for y in range(tile.y, tile.y + tile.height):
                for x in range(tile.x, tile.x + tile.width):
                    if (x, y) in self.owners:
                        raise ValueError('overlapping tile ownership')
                    self.owners[x, y] = tile
        if len(self.owners) != self.width * self.height:
            raise ValueError('incomplete tile ownership')

    def step(self, *, instruction_budget=10000000, delivery_transform=None):
        """Commit a generation only after exact delivery, all CPU completions and oracle match.

        delivery_transform is a fault-injection hook over generation-tagged
        messages. Any failure poisons the run, including partially executed chips;
        callers must create a fresh run to recover, never publish partial output.
        """
        if self.failed:
            raise ValueError('run failed; start a fresh run')
        try:
            return self._step(instruction_budget, delivery_transform)
        except Exception:
            self.failed = True
            raise

    def _step(self, instruction_budget, delivery_transform):
        generation = self.generation + 1
        expected, messages = {}, []
        counts = dict.fromkeys(('chip', 'board', 'tray', 'rack', 'row', 'hall'), 0)
        for tile in self.tiles:
            destination = self.inventory.chips[tile.chip_index]
            for dy in range(-1, tile.height + 1):
                for dx in range(-1, tile.width + 1):
                    x, y = (tile.x + dx) % self.width, (tile.y + dy) % self.height
                    sender = self.owners[x, y]
                    source = self.inventory.chips[sender.chip_index]
                    offset = (dy + 1) * (tile.width + 2) + dx + 1
                    expected[tile.identity, offset] = (sender.identity, source.ingress_port, destination.ingress_port)
                    messages.append((generation, sender.identity, tile.identity, offset, self.grid[y][x]))
                    counts['chip'] += source.identity != destination.identity
                    counts['board'] += (source.owner, source.board) != (destination.owner, destination.board)
                    counts['tray'] += source.tray != destination.tray
                    counts['rack'] += source.rack != destination.rack
                    counts['row'] += source.row != destination.row
                    counts['hall'] += source.hall != destination.hall
        exchange = HaloExchange(generation, expected, self.graph, planner=self.route_planner)
        delivered = []
        for message in delivery_transform(messages) if delivery_transform else messages:
            exchange.deliver(*message)
            delivered.append(message)
        halos, receipts = exchange.commit()  # No chip is touched before this barrier.
        for chip in self.chips:
            chip.reset()
        for tile in self.tiles:
            chip = self.chips[tile.chip_index]
            count = (tile.width + 2) * (tile.height + 2)
            chip.write_bank(tile.hart, 0x5100, bytes(halos[tile.identity, i] for i in range(count)))
            chip.write_bank(tile.hart, 0x5200, struct.pack('<4I', 0x52544c31, tile.width, tile.height, generation))
        executions = []
        for index, chip in enumerate(self.chips):
            execution = chip.run(instruction_budget)
            if (execution['reason'] != 'complete' or any(s != 0x80000000 for s in execution['statuses'])
                    or any(n <= 0 for n in execution['per_core_instructions'])):
                raise ValueError(f'chip {index} did not complete generation {generation}: {execution}')
            executions.append(execution)
        actual = [[0] * self.width for _ in range(self.height)]
        for tile in self.tiles:
            chip = self.chips[tile.chip_index]
            cells = chip.read_bank(tile.hart, 0x5000, tile.width * tile.height)
            output = struct.unpack('<4I', chip.read_bank(tile.hart, 0x7000, 16))
            if output != (0x52544c31, generation, sum(cells), len(cells)) or any(c not in (0, 1) for c in cells):
                raise ValueError(f'invalid firmware completion for {tile.identity}')
            for i, cell in enumerate(cells):
                actual[tile.y + i // tile.width][tile.x + i % tile.width] = cell
        reference = next_grid(self.grid)
        for y, row in enumerate(actual):
            for x, cell in enumerate(row):
                if cell != reference[y][x]:
                    raise ValueError(f'Life mismatch generation={generation} x={x} y={y} actual={cell} expected={reference[y][x]}')
        # Store each potentially long model path once, plus a digest of the exact
        # generation/source/destination/offset delivery sequence for replay.
        routes = sorted(set(receipt['route'] for receipt in receipts))
        delivery_hash = hashlib.sha256(json.dumps(delivered, separators=(',', ':')).encode()).hexdigest()
        self.grid, self.generation = actual, generation
        return {'generation': generation, 'correctness': 'exact', 'grid': [row[:] for row in actual],
                'chips': executions, 'halo_cells': len(receipts), 'cross_boundary_cells': counts,
                'routes': routes, 'delivery_sha256': delivery_hash,
                'boundary_policy': 'toroidal', 'transport_semantics': self.inventory.transport_semantics}
