#!/usr/bin/env python3
"""Unit tests and source-hidden Life qualification through the CompuTwin CLI.

`unit` needs no compiler. `qualify` never substitutes synthetic captures, skips
missing prerequisites, or claims physical execution. Every subprocess is bounded.
"""
import argparse
from dataclasses import asdict, replace
from collections import deque
import hashlib
import json
import os
from pathlib import Path
import platform
import random
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
SOURCE_HIDDEN_FORMAT = 'computwin.riscv-hall-source-hidden.v1'
RUN_FORMAT = 'computwin.riscv-life-run.v1'
REQUIRED_CALLS = ('computwin_resolve_machine', 'computwin_list_components',
                  'computwin_inspect_component', 'computwin_query_connections',
                  'computwin_release_machine')
UNIT_MODULES = ('test_chip_contract', 'test_rv32', 'test_halo_transport',
                'test_placement', 'test_discovery', 'test_firmware_admission',
                'test_end_to_end', 'test_run_cli', 'test_hall_discovery', 'test_execution',
                'test_hall_qualification', 'test_generic_program.GenericProgramTests')


def require(condition, message):
    if not condition:
        raise ValueError(message)


def require_format(found, accepted, what):
    """Admit exactly one identifier; any other value is rejected with the common message."""
    require(found == accepted, f'unsupported {what} format: found {found}, accepted {accepted}')


def require_source_hidden_format(proof):
    require_format(proof.get('format'), SOURCE_HIDDEN_FORMAT, 'source-hidden proof')


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def pin_artifacts(paths):
    return {name: {'path': str(Path(path).resolve()), 'sha256': sha(path)}
            for name, path in paths.items()}


def verify_artifacts(pins):
    for name, entry in pins.items():
        require(sha(entry['path']) == entry['sha256'], f'{name} changed during qualification')


def scalar(grid):
    """Separate full-grid reference; imports no firmware, placement or halo logic."""
    height, width = len(grid), len(grid[0])
    live = {(x, y) for y, row in enumerate(grid) for x, value in enumerate(row) if value}
    return [[int(sum(((x + dx) % width, (y + dy) % height) in live
                    for dx, dy in ((-1, -1), (0, -1), (1, -1), (-1, 0),
                                   (1, 0), (-1, 1), (0, 1), (1, 1)))
                 in ((2, 3) if (x, y) in live else (3,)))
             for x in range(width)] for y in range(height)]


def require_grid(actual, expected):
    require(isinstance(actual, list) and len(actual) == len(expected), 'wrong grid height')
    for row, reference in zip(actual, expected):
        require(isinstance(row, list) and len(row) == len(reference), 'wrong grid width')
        require(all(type(value) is int and value in (0, 1) for value in row), 'nonbinary cells')
        require(row == reference, 'independent scalar mismatch')


def require_execution(record):
    require(record.get('reason') == 'complete', 'incomplete CPU execution')
    require(record.get('statuses') == [0x80000000] * 128, 'missing or failed hart status')
    retired = record.get('per_core_instructions')
    require(isinstance(retired, list) and len(retired) == 128
            and all(type(n) is int and n > 0 for n in retired), 'every hart must execute instructions')
    require(record.get('instructions') == sum(retired), 'instruction totals disagree')
    require(record.get('traps') == [None] * 128, 'CPU trapped')


def require_calls(capture):
    calls = capture.get('calls', [])
    require(bool(calls) and all(call.get('status') == 'ok' for call in calls), 'target call failure or missing receipts')
    require(set(REQUIRED_CALLS) <= {call.get('tool') for call in calls}, 'missing CLI target session lifecycle')
    require(calls[-1]['tool'] == 'computwin_release_machine', 'snapshot not released')


def sealed_model_paths(source):
    """Resolve the model and its matching sidecar using the target CLI naming."""
    source = Path(source).resolve()
    if source.is_dir():
        term = source / 'model.sqlite'
        term_seal = source / 'trust/model.sqlite.json'
        # The normalized file or its seal claims the directory, including a
        # partial publication. A historical sibling cannot mask that failure.
        source = (term if os.path.lexists(term) or os.path.lexists(term_seal)
                  else source / 'system-model.json').resolve()
    seal_name = {'.json': 'system-model.json', '.sqlite': 'model.sqlite.json'}.get(source.suffix)
    require(seal_name is not None, 'sealed model and trust sidecar are required')
    seal = source.parent / 'trust' / seal_name
    require(source.is_file() and seal.is_file(), 'sealed model and trust sidecar are required')
    return source, seal


def stage_model(source, target):
    source, seal = sealed_model_paths(source)
    target.mkdir(parents=True)
    (target / 'trust').mkdir()
    name = 'model.sqlite' if source.suffix == '.sqlite' else 'system-model.json'
    shutil.copyfile(source, target / name)
    shutil.copyfile(seal, target / 'trust' / seal.name)
    return target / name


def stage_stale_model(source, alternate, target):
    """Bind one model to the other model's byte identity without editing either input."""
    staged = stage_model(source, target)
    replacement, _ = sealed_model_paths(alternate)
    replacement_hash = sha(replacement)
    require(sha(staged) != replacement_hash, 'stale-model control requires different model bytes')
    if staged.suffix == replacement.suffix:
        # A complete, valid model read using the untouched old integrity record.
        shutil.copyfile(replacement, staged)
    else:
        # Keep the admitted encoding and present the other archive's digest.
        # Mixing model encodings here would test decoding before integrity.
        _, seal = sealed_model_paths(staged)
        receipt = json.loads(seal.read_text())
        receipt['sha256'] = replacement_hash
        seal.write_text(json.dumps(receipt))
    return staged


def stage_runtime(runtime):
    isolated = runtime / 'examples/workloads/riscv-life'
    isolated.mkdir(parents=True)
    for source in HERE.glob('*.py'):
        shutil.copyfile(source, isolated / source.name)
    for profile in ('execution_profile.json', 'hall_execution_profile.json'):
        shutil.copyfile(HERE / profile, isolated / profile)
    # The isolated runtime admits the contract without the simulation sources.
    contract = Path('specifications/riscv/mesh128-contract.json')
    (runtime / contract.parent).mkdir(parents=True)
    shutil.copyfile(ROOT / contract, runtime / contract)
    return isolated


def require_initial_grid(result, requested):
    grid = result['initial_grid']
    require_grid(grid, requested)
    return grid


def validate_result(result, inventory, capture, firmware_hashes, expected_chips, generations, initial_grid, *, declared_cuts=()):
    from placement import plan
    from rv32 import BACKEND_VERSION
    require(len(inventory.chips) == expected_chips, 'wrong discovered chip population')
    require_format(result.get('format'), RUN_FORMAT, 'run')
    require_format(result.get('backend_version'), BACKEND_VERSION, 'RV32 backend')
    for key in ('source', 'snapshot', 'authority'):
        require(result.get(key) == capture[key], f'run {key} differs from real capture')
    require(result.get('firmware_sha256') == firmware_hashes, 'wrong firmware identity')
    require(result.get('execution_profile_sha256') == inventory.execution_profile_sha256
            and result.get('chip_contract_sha256') == inventory.chip_contract_sha256
            and result.get('specification_hashes') == dict(inventory.specification_hashes), 'wrong model/profile identity')
    require(result.get('chips') == json.loads(json.dumps([asdict(c) for c in inventory.chips])), 'wrong discovered chip mapping')
    require(result.get('switches') == [asdict(s) for s in inventory.switches], 'wrong admitted switch mapping')
    require(result.get('declared_cuts') == json.loads(json.dumps(declared_cuts)), 'wrong fault declarations')
    expected_edges = json.loads(json.dumps([asdict(e) for e in inventory.edges]))
    require(result.get('transport_edges') == expected_edges, 'transport graph changed')
    grid = require_initial_grid(result, initial_grid)
    tiles = plan(inventory, len(grid[0]), len(grid))
    require(result['tiles'] == [asdict(t) for t in tiles], 'wrong placement')
    owners = {(x, y): t
              for t in tiles for y in range(t.y, t.y + t.height)
              for x in range(t.x, t.x + t.width)}
    requests, required_pairs = [], set()
    boundary_counts = dict.fromkeys(('chip', 'board', 'tray', 'rack', 'row', 'hall'), 0)
    for tile in tiles:
        destination = inventory.chips[tile.chip_index]
        for y in range(tile.y - 1, tile.y + tile.height + 1):
            for x in range(tile.x - 1, tile.x + tile.width + 1):
                x_cell, y_cell = x % len(grid[0]), y % len(grid)
                sender = owners[x_cell, y_cell]
                source = inventory.chips[sender.chip_index]
                offset = (y - tile.y + 1) * (tile.width + 2) + x - tile.x + 1
                requests.append((sender.identity, tile.identity, offset, x_cell, y_cell))
                required_pairs.add((source.ingress_port, destination.ingress_port))
                boundary_counts['chip'] += source.identity != destination.identity
                boundary_counts['board'] += (source.owner, source.board) != (destination.owner, destination.board)
                for level in ('tray', 'rack', 'row', 'hall'):
                    boundary_counts[level] += getattr(source, level) != getattr(destination, level)
    edges = {frozenset((e.a, e.b)) for e in inventory.edges}
    anchors = {chip.ingress_port: chip for chip in inventory.chips}
    graph = {}
    for edge in inventory.edges:
        graph.setdefault(edge.a, set()).add(edge.b)
        graph.setdefault(edge.b, set()).add(edge.a)
    switch_tiers = {switch.owner: switch.tier for switch in inventory.switches}
    board_leaves = {}
    for edge in inventory.edges:
        if edge.kind == 'fabric_link':
            for board, leaf in ((edge.a, edge.b), (edge.b, edge.a)):
                if board[1] not in switch_tiers and switch_tiers.get(leaf[1]) == 'leaf':
                    board_leaves[board[1]] = leaf[1]
    route_cache = {}
    def expected_route(source, destination):
        # An independent oracle considers one common spine at a time, instead
        # of using the runner's state-machine planner. Ownership restrictions
        # prohibit compute transit and all third-leaf paths.
        pair = source, destination
        if pair in route_cache:
            return route_cache[pair]
        allowed_sets = [None]
        if switch_tiers:
            hosts = {source[1], destination[1]}
            if source[1] == destination[1]:
                allowed_sets = [hosts]
            else:
                leaves = {board_leaves[source[1]], board_leaves[destination[1]]}
                allowed_sets = ([hosts | leaves] if len(leaves) == 1 else
                                [hosts | leaves | {owner} for owner, tier in switch_tiers.items()
                                 if tier == 'spine'])
        candidates = []
        for allowed in allowed_sets:
            parents, pending = {source: None}, deque([source])
            while pending and destination not in parents:
                node = pending.popleft()
                for neighbor in sorted(graph[node]):
                    if neighbor not in parents and (allowed is None or neighbor[1] in allowed):
                        parents[neighbor] = node
                        pending.append(neighbor)
            if destination in parents:
                path, node = [], destination
                while node is not None:
                    path.append(node); node = parents[node]
                candidates.append(tuple(reversed(path)))
        require(bool(candidates), 'required halo anchors are disconnected')
        route_cache[pair] = min(candidates, key=lambda path: (len(path), path))
        return route_cache[pair]

    records = result.get('generations', [])
    require(len(records) == generations, 'missing generations')
    for number, record in enumerate(records, 1):
        require(record['generation'] == number and record['correctness'] == 'exact'
                and record['boundary_policy'] == 'toroidal', 'invalid generation completion')
        require(record.get('cross_boundary_cells') == boundary_counts, 'wrong boundary delivery counts')
        require(record.get('halo_cells') == sum((t.width + 2) * (t.height + 2) for t in tiles), 'wrong halo delivery count')
        require(len(record['chips']) == expected_chips, 'missing executed chips')
        for cpu in record['chips']:
            require_execution(cpu)
        # Reconstruct every delivered input in destination-tile, halo-row,
        # halo-column order from the previously committed grid. This does not
        # consume the runner's receipts or self-reported delivery digest.
        delivered = [(number, sender, destination, offset, grid[y][x])
                     for sender, destination, offset, x, y in requests]
        delivery_digest = hashlib.sha256(json.dumps(delivered, separators=(',', ':')).encode()).hexdigest()
        require(record.get('delivery_sha256') == delivery_digest, 'wrong delivery digest')
        require(record.get('transport_semantics') == inventory.transport_semantics, 'wrong transport semantics')
        grid = scalar(grid)
        require_grid(record['grid'], grid)
        # Coverage is established from placement, independently of the route
        # planner. Each required ordered anchor pair appears exactly once.
        routes = [tuple(tuple(port) for port in route) for route in record['routes']]
        route_pairs = [(route[0], route[-1]) for route in routes if route]
        require(len(route_pairs) == len(routes) == len(required_pairs)
                and set(route_pairs) == required_pairs, 'incomplete or duplicate route coverage')
        crossings = set()
        for route in routes:
            require(route and route[0] in anchors and route[-1] in anchors, 'route lacks admitted anchors')
            require(all(frozenset((a, b)) in edges for a, b in zip(route, route[1:])), 'route uses an absent edge')
            a, b = anchors[route[0]], anchors[route[-1]]
            if switch_tiers:
                switch_owners = []
                for port in route:
                    owner = port[1]
                    require(owner in (a.owner, b.owner) or owner in switch_tiers,
                            'route uses a compute transit bypass')
                    if owner in switch_tiers and (not switch_owners or switch_owners[-1] != owner):
                        switch_owners.append(owner)
                tiers = [switch_tiers[owner] for owner in switch_owners]
                # Independent path-shape check: the production planner cannot
                # make a third leaf or repeated spine an admissible detour.
                if a.owner == b.owner:
                    require(not tiers, 'same-board route leaves its host transport')
                else:
                    source_leaf, destination_leaf = board_leaves[a.owner], board_leaves[b.owner]
                    expected_tiers = (['leaf'] if source_leaf == destination_leaf
                                      else ['leaf', 'spine', 'leaf'])
                    require(tiers == expected_tiers and switch_owners[0] == source_leaf
                            and switch_owners[-1] == destination_leaf
                            and len(set(switch_owners)) == len(switch_owners),
                            'route violates leaf/spine tiers')
            require(tuple(route) == expected_route(route[0], route[-1]), 'route differs from deterministic admitted path')
            for level, different in [('chip', a.identity != b.identity),
                                     ('board', (a.owner, a.board) != (b.owner, b.board)),
                                     ('tray', a.tray != b.tray), ('rack', a.rack != b.rack),
                                     ('row', a.row != b.row), ('hall', a.hall != b.hall)]:
                if different: crossings.add(level)
        if expected_chips == 16 and not inventory.switches:
            require(crossings == {'chip', 'board', 'tray', 'rack'}, 'missing cross-boundary routes')
            require(all(record['cross_boundary_cells'][k] > 0 for k in crossings), 'missing cross-boundary halo cells')
    return {'chips': expected_chips, 'cores': expected_chips * 128, 'generations': generations,
            'grid_width': len(grid[0]), 'grid_height': len(grid), 'independent_oracle': 'exact'}


def invoke(command, log, env, receipts, *, expected_failure=False, timeout=1800):
    start = time.monotonic()
    with log.open('w') as stream:
        process = subprocess.Popen(list(map(str, command)), stdout=stream, stderr=subprocess.STDOUT,
                                   env=env, start_new_session=True)
        try:
            process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            try: os.killpg(process.pid, signal.SIGTERM)
            except ProcessLookupError: pass
            try: process.wait(timeout=2)
            except subprocess.TimeoutExpired: pass
            # The leader may exit before a descendant that ignores SIGTERM.
            try: os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError: pass
            process.wait()
            receipts.append({'command': list(map(str, command)), 'exit_code': process.returncode,
                             'timed_out': True, 'elapsed_seconds': time.monotonic() - start,
                             'log': str(log)})
            raise
    receipts.append({'command': list(map(str, command)), 'exit_code': process.returncode,
                     'elapsed_seconds': time.monotonic() - start, 'log': str(log)})
    require((process.returncode != 0) == expected_failure, f'unexpected exit status: {log}')


def invoke_capture(command, log, env, receipts, *, expected_failure=False):
    with tempfile.TemporaryDirectory(prefix='capture-', dir=log.parent) as scratch:
        invoke([*command, '--scratch-root', Path(scratch) / 'session'], log, env, receipts,
               expected_failure=expected_failure)


def fault_controls(inventory, firmware, grid, directory):
    """Run negative controls on actual discovered inventory and compiled images."""
    from execution import LifeRun
    failures = {}
    for fault in ('corner', 'stale'):
        run = LifeRun(inventory, firmware, grid)
        def change(messages):
            if fault == 'corner': return [m for m in messages if m[3] != 0]
            return [(m[0] - 1, *m[1:]) for m in messages]
        try:
            run.step(delivery_transform=change)
        except ValueError as error:
            require(run.generation == 0 and run.grid == grid
                    and all(c.instructions == 0 for chip in run.chips for c in chip.cores), 'delivery fault executed CPUs')
            failures[fault] = str(error)
        else:
            raise ValueError(f'{fault} control escaped')
    # A corrupted mapping must not be allowed to publish a partial generation.
    chip = inventory.chips[0]
    wrong_core = replace(chip.cores[1], hart=chip.cores[0].hart)
    wrong_chip = replace(chip, cores=(chip.cores[0], wrong_core, *chip.cores[2:]))
    broken = replace(inventory, chips=(wrong_chip, *inventory.chips[1:]))
    try:
        run = LifeRun(broken, firmware, grid)
        run.step()
    except ValueError as error:
        failures['core_mapping'] = str(error)
    else:
        raise ValueError('wrong core mapping control escaped')
    (directory / 'fault-controls.json').write_text(json.dumps(failures, indent=2) + '\n')
    return failures


def qualify(args):
    from discovery import discover_capture
    from firmware_images import load_images
    from placement import plan
    artifacts = pin_artifacts({'checker': __file__, 'computwin': args.computwin, 'capture_client': HERE / 'capture.mjs'})
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    hidden = json.loads(args.source_hidden_proof.read_text())
    require_source_hidden_format(hidden)
    require(hidden.get('root_absent') is True and not Path(hidden['owned_authoring_root']).exists(),
            'authoring root is still present')
    require(len(hidden.get('input_paths_absent', {})) >= 6
            and all(absent is True and not Path(path).exists()
                    for path, absent in hidden['input_paths_absent'].items()), 'authoring inputs are not hidden')
    model_hashes = {entry['sha256'] for entry in hidden['models']}
    full_model, _ = sealed_model_paths(args.full_model)
    changed_model, _ = sealed_model_paths(args.changed_model)
    require({'sha256:' + sha(full_model), 'sha256:' + sha(changed_model)} <= model_hashes,
            'source-hidden proof names different model bytes')
    env = dict(os.environ, COMPUTWIN_YOSYS='/nonexistent/computwin-qualification-yosys',
               COMPUTWIN_TCLSH='/nonexistent/computwin-qualification-tclsh')
    receipts, summaries = [], {}
    invoke([sys.executable, '-m', 'unittest', 'discover', '-s',
            ROOT / 'tests/workloads/riscv_life', '-p', 'test_capture_cli.py', '-v'],
           out / 'capture-lifecycle-test.log', env, receipts)
    runtime = out / 'runtime'
    isolated = stage_runtime(runtime)
    firmware = out / 'firmware'
    shutil.copytree(args.firmware, firmware)
    hashes = [hashlib.sha256(blob).hexdigest() for blob in load_images(firmware)]
    captures, inventories = {}, {}
    for label, source, expected in [('full', full_model, 16), ('changed', changed_model, 1)]:
        model = stage_model(source, out / label / 'model')
        capture_path = out / label / 'capture.json'
        invoke_capture([args.node, HERE / 'capture.mjs', '--executable', args.computwin.resolve(),
                '--root', model.parent, '--machine', model, '--owner', args.owner, '--output', capture_path],
               out / label / 'capture.log', env, receipts)
        capture = json.loads(capture_path.read_text())
        require_calls(capture)
        require(capture['source']['uri'] == model.as_uri()
                and capture['source']['sha256'] == 'sha256:' + sha(model), 'capture did not resolve staged model bytes')
        inventory = discover_capture(capture)
        require(len(inventory.chips) == expected, f'{label} profile population mismatch')
        captures[label], inventories[label] = capture, inventory
    require(captures['full']['source']['sha256'] != captures['changed']['source']['sha256'], 'topology did not change')
    require(len({(c.owner, c.board) for c in inventories['full'].chips}) == 8
            and len({c.tray for c in inventories['full'].chips}) == 4
            and len({c.rack for c in inventories['full'].chips}) == 2, 'full board/tray/rack population mismatch')
    for label, width, height, generations in [('full', 193, 97, 4), ('changed', 17, 9, 3)]:
        inventory = inventories[label]
        tiles = plan(inventory, width, height)
        # Gliders straddle every software chip boundary and the periodic corner.
        points = {(tile.x - 1, tile.y - 1) for tile in tiles if tile.hart == 0}
        points.add((width - 2, height - 2))
        gliders = [[0] * width for _ in range(height)]
        for x, y in points:
            for dx, dy in ((1, 0), (2, 1), (0, 2), (1, 2), (2, 2)):
                gliders[(y + dy) % height][(x + dx) % width] = 1
        rng = random.Random(507)
        random_grid = [[int(rng.random() < .3) for _ in range(width)] for _ in range(height)]
        for pattern, grid in [('gliders', gliders), ('seed-507', random_grid)]:
            grid_path = out / label / (pattern + '-grid.json')
            grid_path.write_text(json.dumps(grid))
            result_path = out / label / (pattern + '-result.json')
            command = [sys.executable, isolated / 'run.py', '--capture', out / label / 'capture.json',
                       '--firmware', firmware, '--grid', grid_path, '--generations', generations, '--output', result_path]
            invoke(command, out / label / (pattern + '.log'), env, receipts)
            result = json.loads(result_path.read_text())
            summaries[label + '/' + pattern] = validate_result(result, inventory, captures[label], hashes, expected_chips=len(inventory.chips), generations=generations, initial_grid=grid)
            if label == 'changed' and pattern == 'gliders':
                replay = out / label / 'replay.json'
                invoke([*command[:-1], replay], out / label / 'replay.log', env, receipts)
                require(json.loads(replay.read_text()) == result, 'deterministic replay differs')
                fault_controls(inventory, firmware, grid, out / label)
    # Corrupt firmware/model bytes while retaining their original integrity records.
    bad_firmware = out / 'stale-firmware'
    shutil.copytree(firmware, bad_firmware)
    first_image = bad_firmware / 'core-000.bin'
    blob = bytearray(first_image.read_bytes()); blob[0] ^= 1; first_image.write_bytes(blob)
    try: load_images(bad_firmware)
    except ValueError: pass
    else: raise ValueError('stale firmware control escaped')
    bad_model = stage_stale_model(changed_model, full_model, out / 'stale-model')
    bad_capture = out / 'stale-model-capture.json'
    bad_log = out / 'stale-model.log'
    invoke_capture([args.node, HERE / 'capture.mjs', '--executable', args.computwin.resolve(),
            '--root', bad_model.parent, '--machine', bad_model, '--owner', args.owner,
            '--output', bad_capture], bad_log, env, receipts, expected_failure=True)
    require('integrity' in bad_log.read_text().lower() and not bad_capture.exists(),
            'stale-model control did not reject integrity atomically')
    # The real full capture must lose reachability when its cross-rack cables are removed.
    disconnected = json.loads(json.dumps(captures['full']))
    switch_racks = {}
    for detail in disconnected['details']:
        properties = detail['properties']
        if properties['node_kind']['value'] == 'switch':
            switch_racks[detail['entity']['path']] = next(row['path'] for row in
                properties['hierarchy_ancestry']['value'] if row['kind'] == 'rack')
    def cross_rack(relation):
        if relation['kind'] == 'fabric_link':
            a, b = relation['from'], relation['to']
        elif relation['kind'] == 'physical_cable':
            a, b = relation['connector_a']['port'], relation['connector_b']['port']
        else:
            return False
        left, right = switch_racks.get(a.get('device_path')), switch_racks.get(b.get('device_path'))
        return left is not None and right is not None and left != right
    disconnected['connections'] = [row for row in disconnected['connections'] if not cross_rack(row)]
    require(len(disconnected['connections']) < len(captures['full']['connections']), 'no cross-rack control edges removed')
    try: discover_capture(disconnected)
    except ValueError as error:
        require('transport' in str(error) or 'disconnected' in str(error), 'disconnected control failed for unrelated reason')
    else: raise ValueError('disconnected cross-rack control escaped')
    # Compile an actual incorrect B4/S23 kernel; the independent oracle must reject it.
    mutant = out / 'wrong-rule-source'
    mutant.mkdir()
    shutil.copyfile(HERE / 'build_firmware.py', mutant / 'build_firmware.py')
    shutil.copytree(HERE / 'firmware', mutant / 'firmware')
    kernel = mutant / 'firmware/life.c'
    source = kernel.read_text()
    require('sum == 3u' in source, 'wrong-rule control no longer matches kernel')
    kernel.write_text(source.replace('sum == 3u', 'sum == 4u'))
    invoke([sys.executable, mutant / 'build_firmware.py', '--output', out / 'wrong-rule-firmware'],
           out / 'wrong-rule-build.log', env, receipts)
    bad_output = out / 'wrong-rule-result.json'
    invoke([sys.executable, isolated / 'run.py', '--capture', out / 'changed/capture.json',
            '--firmware', out / 'wrong-rule-firmware', '--grid', out / 'changed/gliders-grid.json',
            '--generations', '1', '--output', bad_output], out / 'wrong-rule.log', env, receipts, expected_failure=True)
    require('Life mismatch' in (out / 'wrong-rule.log').read_text() and not bad_output.exists(),
            'wrong-rule control did not fail the scalar oracle atomically')
    verify_artifacts(artifacts)
    proof = {'format': 'computwin.riscv-life-qualification.v1', 'result': 'pass',
             'scope': 'functional simulation; not physical execution or hardware performance',
             'platform': platform.platform(), 'python': sys.version,
             'source_hidden_build_proof': hidden,
             'fault_controls': ['wrong B3/S23 rule', 'omitted corner halo', 'stale generation',
                                'wrong core mapping', 'disconnected cross-rack path',
                                'stale firmware bytes', 'stale sealed-model identity'],
             'artifacts_pinned_before_execution': artifacts,
             'computwin_sha256': artifacts['computwin']['sha256'],
             'checker_sha256': artifacts['checker']['sha256'], 'firmware_sha256': hashes,
             'source_hidden': 'CLI target roots contain only the sealed model and trust record. The execution runtime contains Python and pinned profiles.',
             'cases': summaries, 'commands': receipts}
    (out / 'evidence.json').write_text(json.dumps(proof, indent=2) + '\n')
    print(json.dumps({'result': 'pass', 'evidence': str(out / 'evidence.json')}))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest='mode', required=True)
    modes.add_parser('unit', help='mandatory bounded tool-free regression selection')
    larger = modes.add_parser('qualify', help='full and changed source-hidden qualification through CLI target sessions')
    for option in ('computwin', 'full-model', 'changed-model', 'firmware', 'source-hidden-proof', 'output'):
        larger.add_argument('--' + option, type=Path, required=True)
    larger.add_argument('--owner', default='DC')
    larger.add_argument('--node', default='node')
    args = parser.parse_args()
    if args.mode == 'unit':
        sys.path.insert(0, str(ROOT / 'tests/workloads/riscv_life'))
        result = unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromNames(UNIT_MODULES))
        require(result.testsRun > 0 and not result.skipped and result.wasSuccessful(), 'mandatory unit selection failed or skipped')
    else:
        qualify(args)


if __name__ == '__main__':
    main()
