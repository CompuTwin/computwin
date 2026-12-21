"""Deterministic complete placement using discovered core coordinates and capacity."""
from dataclasses import dataclass
import json
import math


@dataclass(frozen=True)
class Tile:
    identity: str
    chip_index: int
    hart: int
    x: int
    y: int
    width: int
    height: int


def _partition(length, pieces):
    base, extra = divmod(length, pieces)
    sizes = [base + (i < extra) for i in range(pieces)]
    positions, current = [], 0
    for size in sizes:
        positions.append(current)
        current += size
    return positions, sizes


def plan(inventory, width, height):
    """Use every admitted core; reject dimensions that cannot fit the workload ABI.

    Chips occupy a deterministic rectangular software arrangement. This is grid
    ownership, not a claim about physical geometry or network adjacency. Routes
    are separately derived from the admitted transport graph.
    """
    if any(type(n) is not int or n <= 0 for n in (width, height)):
        raise ValueError('grid dimensions must be positive integers')
    chips = inventory.chips
    if not chips:
        raise ValueError('no discovered chips')
    shapes = set()
    for chip in chips:
        coords = {(core.x, core.y) for core in chip.cores}
        if not coords:
            raise ValueError('chip has no discovered cores')
        nx, ny = max(x for x, y in coords) + 1, max(y for x, y in coords) + 1
        if coords != {(x, y) for y in range(ny) for x in range(nx)} or len(coords) != len(chip.cores):
            raise ValueError('incomplete discovered core grid')
        if any(core.capacity_bytes < 32768 for core in chip.cores):
            raise ValueError('bank cannot hold firmware, buffers, and reserved stack')
        shapes.add((nx, ny))
    if len(shapes) != 1:
        raise ValueError('mixed chip shapes unsupported by this workload version')
    nx, ny = shapes.pop()
    candidates = []
    for columns in range(1, len(chips) + 1):
        if len(chips) % columns:
            continue
        rows = len(chips) // columns
        tx, ty = columns * nx, rows * ny
        if tx <= width <= tx * 8 and ty <= height <= ty * 8:
            candidates.append((abs(math.log((width * ty) / (height * tx))), columns, rows))
    if not candidates:
        raise ValueError('grid cannot give every core a nonempty tile within the 8x8 ABI')
    _, columns, rows = min(candidates)
    xs, widths = _partition(width, columns * nx)
    ys, heights = _partition(height, rows * ny)
    tiles = []
    for index, chip in enumerate(chips):
        for core in sorted(chip.cores, key=lambda core: core.hart):
            x, y = (index % columns) * nx + core.x, (index // columns) * ny + core.y
            identity = json.dumps([chip.owner, chip.component, core.component], separators=(',', ':'))
            tiles.append(Tile(identity, index, core.hart, xs[x], ys[y], widths[x], heights[y]))
    if len({tile.identity for tile in tiles}) != len(tiles):
        raise ValueError('duplicate discovered tile identity')
    return tuple(tiles)
