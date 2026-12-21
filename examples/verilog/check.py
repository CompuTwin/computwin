#!/usr/bin/env python3
"""Elaborate the bounded Verilog examples and compare their facts to native sources.

This is an experiment auditor, not a production Verilog importer. Yosys owns
parsing/elaboration. Only hierarchy, attachment nets, and explicit rt_* metadata
are interpreted here. No simulation or synthesis optimization is performed.
"""
import argparse
from collections import defaultdict
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[2]
TOPS = ('cpu_node', 'gpu_node', 'minimal_leaf_spine')
ATTRIBUTES = {'rt_kind', 'rt_internal_kind', 'rt_port_prefix', 'rt_tier',
              'rt_domain', 'rt_socket', 'rt_name', 'rt_name_prefix', 'rt_index',
              'rt_medium', 'rt_connector'}
SOURCES = {
    'cpu_node': 'examples/templates/cpu-node.yaml',
    'gpu_node': 'examples/templates/gpu-node.yaml',
    'minimal_leaf_spine': 'examples/getting-started/01-minimal-leaf-spine.intent.yaml',
}
CURRENT_PHYSICAL_FORMAT = 'computwin-verilog-physical-v1'


def admit_current_verilog_physical_format(value):
    return value == CURRENT_PHYSICAL_FORMAT


def require(condition, message):
    if not condition:
        raise ValueError(message)


def integer(value):
    require(isinstance(value, str) and value and set(value) <= {'0', '1'},
            f'expected a known integer parameter, got {value!r}')
    return int(value, 2)


def run(argv, directory, name, env=None):
    result = subprocess.run(list(map(str, argv)), cwd=directory, capture_output=True,
                            text=True, timeout=120, env=env)
    (directory / f'{name}.log').write_text(result.stdout + result.stderr)
    (directory / f'{name}.command.json').write_text(json.dumps({
        'argv': list(map(str, argv)), 'cwd': str(directory), 'exit_code': result.returncode,
    }, indent=2) + '\n')
    require(result.returncode == 0, f'{name} failed; see {directory / (name + ".log")}')
    return result


def sha256(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


class Inventory:
    """Resolve nets across module boundaries without flattening away identity."""
    def __init__(self, design, top):
        self.modules = design['modules']
        self.nodes = {}
        self.internal = {}
        self.endpoints = {}
        self.cable_cells = []
        self.parent = {}
        self.visit(top, top, '', {}, {}, None)
        attachments = defaultdict(list)
        for endpoint, bit in self.endpoints.items():
            attachments[self.find(bit)].append(endpoint)
        for peers in attachments.values():
            require(len(peers) == 1, 'bare net joins device ports without an explicit cable')
        self.cables = []
        occupied = set()
        for cell in self.cable_cells:
            ends = []
            for terminal in ('a', 'b'):
                peers = attachments.get(self.find(cell['ports'][terminal][0]), [])
                require(len(peers) == 1, f'cable endpoint parity: {cell["hdl"]}.{terminal} has {peers}')
                require(peers[0] not in occupied, f'cable endpoint parity: port used twice: {peers[0]}')
                occupied.add(peers[0])
                ends.append(peers[0])
            self.cables.append({'endpoints': sorted(ends), 'medium': cell['attrs']['rt_medium'],
                                'connector': cell['attrs']['rt_connector'],
                                'length_m': integer(cell['params']['LENGTH_MM']) / 1000,
                                'strands': integer(cell['params']['STRANDS'])})

    def find(self, bit):
        self.parent.setdefault(bit, bit)
        if self.parent[bit] != bit:
            self.parent[bit] = self.find(self.parent[bit])
        return self.parent[bit]

    def join(self, a, b):
        self.parent[self.find(a)] = self.find(b)

    def visit(self, module_name, hdl, path, overrides, bindings, owner, cell_attrs=None):
        module = self.modules[module_name]
        attrs = {**module.get('attributes', {}), **(cell_attrs or {})}
        for key in attrs:
            require(not key.startswith('rt_') or key in ATTRIBUTES,
                    f'unauthored machine fact or unsupported metadata: {hdl}.{key}')
        params = {**module.get('parameter_default_values', {}), **overrides}
        require(not module.get('processes'), f'behavioral process outside inventory profile: {hdl}')
        ports = {}
        for name, port in module.get('ports', {}).items():
            require(port['direction'] == 'inout', f'expected passive attachment port: {hdl}.{name}')
            require(all(isinstance(bit, int) for bit in port['bits']), f'constant attachment: {hdl}.{name}')
            ports[name] = [(hdl, bit) for bit in port['bits']]
            if bindings:
                require(name in bindings and len(bindings[name]) == len(ports[name]),
                        f'missing or wrong-width attachment: {hdl}.{name}')
                for a, b in zip(ports[name], bindings[name]):
                    self.join(a, b)
        item = {'hdl': hdl, 'path': path, 'kind': attrs.get('rt_kind'),
                'attrs': attrs, 'params': params, 'ports': ports}
        if item['kind'] == 'cable':
            require(set(ports) == {'a', 'b'} and all(len(v) == 1 for v in ports.values()),
                    f'invalid cable interface: {hdl}')
            self.cable_cells.append(item)
        elif item['kind']:
            require(item['kind'] in {'compute', 'switch', 'rack', 'tray', 'row', 'hall', 'datacenter'},
                    f'unsupported inventory kind: {hdl}')
            require(path not in self.nodes, f'duplicate source identity: {path}')
            self.nodes[path] = item
            if item['kind'] in {'compute', 'switch'}:
                owner = path
                require(len(ports) == 1 and 'rt_port_prefix' in attrs, f'invalid device interface: {hdl}')
                for index, bit in enumerate(next(iter(ports.values()))):
                    self.endpoints[f'{path}.{attrs["rt_port_prefix"]}{index}'] = bit
        if 'rt_internal_kind' in attrs:
            require(owner is not None, f'internal component without compute owner: {hdl}')
            key = (owner, path.rsplit('.', 1)[-1])
            require(key not in self.internal, f'duplicate internal component: {key}')
            self.internal[key] = item
        for name, cell in module.get('cells', {}).items():
            require(cell['type'] in self.modules, f'logic cell outside inventory profile: {hdl}.{name}')
            ca = cell.get('attributes', {})
            alias = ca.get('rt_name', name)
            if 'rt_name_prefix' in ca:
                alias = ca['rt_name_prefix'] + str(integer(ca['rt_index']))
            child_path = f'{path}.{alias}' if path else alias
            child_bindings = {}
            for port, bits in cell['connections'].items():
                require(all(isinstance(bit, int) for bit in bits), f'constant attachment: {hdl}.{name}.{port}')
                child_bindings[port] = [(hdl, bit) for bit in bits]
            self.visit(cell['type'], f'{hdl}.{name}', child_path, cell.get('parameters', {}),
                       child_bindings, owner, ca)

    def devices(self):
        return {path: {'kind': node['kind'], 'ports': len(next(iter(node['ports'].values()))),
                       'height_u': integer(node['params']['HEIGHT_U']),
                       'tier': node['attrs'].get('rt_tier')}
                for path, node in self.nodes.items() if node['kind'] in {'compute', 'switch'}}


def closed_form(top):
    """Expected inventory as formulas of the example's own HDL parameters (RT-ARCH-809).

    Nothing here is read from a saved expansion: counts, port numbers, lengths and rack
    positions follow from the parameters written in `<top>.v` and `lib/leaf_spine.v`.
    """
    if top == 'minimal_leaf_spine':
        rows, nodes, leaves, spines, links, ports = 2, 4, 2, 1, 4, 16
        node_height, patch_m, uplink_m, pitch_m, row_pitch_m = 2, 2.0, 8.0, 0.6, 2.4
        hierarchy = {'DC': 'datacenter', 'DC.HALL': 'hall'}
        devices, racks, cables = {}, {}, []
        down = lambda r: f'DC.HALL.ROW_{r}.LEAF_RACK_0.leaf'
        up = 'DC.HALL.SPINE_ROW.SPINE_RACK_0.spine'
        for r in range(rows):
            row = f'DC.HALL.ROW_{r}'
            hierarchy[row] = 'row'
            hierarchy[f'{row}.RACK_0'] = 'rack'
            hierarchy[f'{row}.LEAF_RACK_0'] = 'rack'
            hierarchy[down(r)] = 'switch'
            racks[f'{row}.RACK_0'] = [0, 0, r * row_pitch_m]
            racks[f'{row}.LEAF_RACK_0'] = [pitch_m, 0, r * row_pitch_m]
            devices[down(r)] = {'kind': 'switch', 'ports': ports, 'height_u': 1, 'tier': 'leaf'}
            for n in range(nodes):
                node = f'{row}.RACK_0.node{n}'
                hierarchy[node] = 'compute'
                devices[node] = {'kind': 'compute', 'ports': 1, 'height_u': node_height, 'tier': None}
                cables.append((f'{down(r)}.p{n}', f'{node}.nic0', patch_m))
            for k in range(links):
                # Leaf-major attachment (leaf * SPINES + spine) * LINKS + link meets the
                # spine-major attachment (spine * LEAVES + leaf) * LINKS + link; the leaf
                # uplinks are its ports 8..11 (`assign uplinks = leaf_ports[11:8]`).
                cables.append((f'{down(r)}.p{ports // 2 + k}', f'{up}.p{r * links + k}', uplink_m))
        hierarchy['DC.HALL.SPINE_ROW'] = 'row'
        hierarchy['DC.HALL.SPINE_ROW.SPINE_RACK_0'] = 'rack'
        hierarchy[up] = 'switch'
        racks['DC.HALL.SPINE_ROW.SPINE_RACK_0'] = [0, 0, rows * row_pitch_m]
        devices[up] = {'kind': 'switch', 'ports': ports, 'height_u': 1, 'tier': 'spine'}
        return {'hierarchy': hierarchy, 'devices': devices, 'racks': racks,
                'cables': [{'endpoints': sorted(c[:2]), 'medium': 'fiber', 'connector': 'LcDuplex',
                            'length_m': c[2], 'strands': 2} for c in cables],
                'rack_type': 'standard', 'rack_units': 42}
    nodes = 1 if top == 'cpu_node' else 2
    base = 'Lab.FillIn'
    hierarchy = {'Lab': 'datacenter', base: 'rack'}
    devices = {}
    for n in range(nodes):
        tray = f'{base}.machine' if top == 'cpu_node' else f'{base}.node{n}'
        device = f'{tray}.host' if top == 'cpu_node' else f'{tray}.accelerator'
        hierarchy[tray] = 'tray'
        hierarchy[device] = 'compute'
        devices[device] = {'kind': 'compute', 'ports': 1, 'height_u': 1, 'tier': None}
    return {'hierarchy': hierarchy, 'devices': devices, 'racks': {base: [0, 0, 0]},
            'cables': [], 'rack_type': 'rack', 'rack_units': 4}


EIA_310_RACK_UNIT_M = 0.04445
RACK_MODULE_M = 0.6


def check_physical(data, inventory, expected, top):
    require(set(data) <= {'format', 'top', 'source', 'bindings', 'device_optic'}, 'unknown physical metadata field')
    require(admit_current_verilog_physical_format(data.get('format')),
            'unsupported physical metadata format: found '
            f"{data.get('format')}, accepted {CURRENT_PHYSICAL_FORMAT}")
    require(data.get('top') == top, 'physical metadata top mismatch')
    require(data['source'] == SOURCES[top], 'physical metadata source mismatch')
    by_hdl = {n['hdl']: n for n in inventory.nodes.values()}
    seen = set()
    for binding in data['bindings']:
        require(set(binding) == {'target', 'facts'}, 'unknown physical binding field')
        target = binding['target']
        require(target in by_hdl, f'unknown physical target: {target}')
        node = by_hdl[target]
        require(node['kind'] == 'rack', f'physical target is not a rack: {target}')
        path = node['path']
        require(path not in seen, f'duplicate physical target: {target}')
        seen.add(path)
        actual = binding['facts']
        wanted = {'rack_type': expected['rack_type'], 'rack_units': expected['rack_units'],
                  'position_m': expected['racks'][path]}
        if top != 'minimal_leaf_spine':
            # Machine racks hold 1U slots on the EIA-310 pitch in the 0.6 m rack module that
            # the fabric example's own rack spacing uses (`pitch_m` in `closed_form`).
            wanted['slot_pitch_m'] = EIA_310_RACK_UNIT_M
            wanted['width_m'] = RACK_MODULE_M
        require(actual == wanted, f'physical fact parity: {target}: {actual} != {wanted}')
    require(seen == set(expected['racks']), 'physical rack coverage mismatch')
    if top == 'minimal_leaf_spine':
        optic = data['device_optic']
        connectors = {cable['connector'] for cable in inventory.cables}
        # The single-lane LC duplex fiber the HDL cables declare (`rt_connector`) is carried by
        # an SFP at the authored 100 Gb/s; the exact optic, not "any listed".
        require(len(connectors) == 1 and
                optic == {'form_factor': 'SFP', 'capacity_gbps': 100, 'connector': next(iter(connectors))},
                'device optic parity mismatch')
    else:
        require('device_optic' not in data, 'unauthored machine fact: device optic')


def check_cpu(inventory):
    """Eight NUMA domains `a`..`h`, each with one CPU and one memory; the first four are on
    socket_a and the last four on socket_b. The NIC component is bound to the compute's port."""
    owner = 'Lab.FillIn.machine.host'
    expected = {}
    for index, letter in enumerate('abcdefgh'):
        socket = 'socket_a' if index < 4 else 'socket_b'
        for kind in ('cpu', 'memory'):
            expected[(owner, f'{kind}_{letter}')] = (kind, f'domain_{letter}', socket)
    expected[(owner, 'nic')] = ('nic', None, None)
    actual = {key: (v['attrs']['rt_internal_kind'], v['attrs'].get('rt_domain'), v['attrs'].get('rt_socket'))
              for key, v in inventory.internal.items()}
    require(actual == expected, 'CPU internal inventory/NUMA membership parity mismatch')
    component = inventory.internal[(owner, 'nic')]
    bit, = component['ports']['fabric']
    endpoint = inventory.endpoints[f'{owner}.nic0']
    require(inventory.find(bit) == inventory.find(endpoint), 'CPU NIC binding parity mismatch')
    require(all(not v['ports'] for v in inventory.internal.values()
                if v['attrs']['rt_internal_kind'] != 'nic'), 'invented CPU internal wiring')
    return len([v for v in expected.values() if v[0] == 'cpu'])


def audit(args):
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    require(not (output / 'report.json').exists(), 'output already has a report; use a fresh directory')
    report = {'status': 'passed', 'profile': 'structural-inventory-experiment-v1',
              'scope': 'inventory, attachment connectivity, NUMA membership, bound rack facts, optics',
              'not_verified': ['behavior', 'synthesis', 'placement feasibility', 'intent solver equivalence',
                               'complete physical geometry', 'native Verilog ingestion'], 'inputs': {}}
    report['native_binary_sha256'] = sha256(Path(args.computwin))
    report['checker_sha256'] = sha256(Path(__file__))
    for top in TOPS:
        directory = output / top
        directory.mkdir(exist_ok=True)
        filenames = ('primitives.v', f'{top}.v')
        if top == 'minimal_leaf_spine':
            filenames += ('lib/leaf_spine.v',)
        for filename in filenames:
            contents = (args.examples / filename).read_bytes()
            (directory / filename).parent.mkdir(parents=True, exist_ok=True)
            (directory / filename).write_bytes(contents)
            report['inputs'][filename] = hashlib.sha256(contents).hexdigest()
        run([args.yosys, '-Q', '-T', '-p', f'read_verilog -defer {" ".join(filenames)}; '
             f'hierarchy -check -top {top}; write_json elaborated.json'], directory, 'elaborate')
        design = json.loads((directory / 'elaborated.json').read_text())
        report['yosys'] = design['creator']
        inventory = Inventory(design, top)
        physical_path = args.examples / f'{top}.constraints.json'
        physical = json.loads(physical_path.read_text())
        report['inputs'][physical_path.name] = hashlib.sha256(physical_path.read_bytes()).hexdigest()
        expected = closed_form(top)
        require({p: n['kind'] for p, n in inventory.nodes.items()} == expected['hierarchy'],
                f'{top}: hierarchy parity mismatch')
        require(inventory.devices() == expected['devices'], f'{top}: device inventory parity mismatch')
        require({p for p, n in inventory.nodes.items() if n['kind'] == 'rack'} == set(expected['racks']),
                f'{top}: rack inventory parity mismatch')
        order = lambda c: c['endpoints']
        require(sorted(inventory.cables, key=order) == sorted(expected['cables'], key=order),
                f'{top}: cable endpoint parity mismatch')
        check_physical(physical, inventory, expected, top)
        result = {'compute_devices': sum(d['kind'] == 'compute' for d in inventory.devices().values()),
                  'switches': sum(d['kind'] == 'switch' for d in inventory.devices().values()),
                  'cables': len(inventory.cables)}
        if top == 'cpu_node':
            result['numa_domains'] = check_cpu(inventory)
        else:
            require(not inventory.internal, f'unauthored internal components in {top}')
        if top == 'gpu_node':
            result['gpu_count_known'] = False
        report[top] = result
        (directory / 'inventory.json').write_text(json.dumps({
            'format': 'computwin-verilog-inventory-experiment-v1',
            'source': SOURCES[top],
            'devices': inventory.devices(), 'cables': inventory.cables,
            'hierarchy': [{'source_path': p, 'hdl_path': n['hdl'], 'kind': n['kind']}
                          for p, n in inventory.nodes.items()],
            'internal_components': [
                {'owner': owner, 'id': name, 'kind': n['attrs']['rt_internal_kind'],
                 **({'configured_numa_domain_id': n['attrs']['rt_domain'],
                     'configured_numa_socket_id': n['attrs']['rt_socket']}
                    if 'rt_domain' in n['attrs'] else {})}
                for (owner, name), n in inventory.internal.items()],
            'physical_bindings': physical['bindings'],
        }, indent=2) + '\n')
    (output / 'report.json').write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps(report, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--examples', type=Path, default=Path(__file__).resolve().parent)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--yosys', default='yosys')
    parser.add_argument('--computwin', default=str(ROOT / 'target/debug/computwin'))
    args = parser.parse_args()
    # Resolve executables before running them from isolated output directories.
    for name in ('yosys', 'computwin'):
        value = getattr(args, name)
        found = shutil.which(value)
        require(found is not None, f'{name} executable not found: {value}')
        setattr(args, name, str(Path(found).resolve()))
    audit(args)


if __name__ == '__main__':
    try:
        main()
    except (ValueError, KeyError, OSError, subprocess.TimeoutExpired) as exc:
        print(f'Verilog example check failed: {exc}', file=sys.stderr)
        sys.exit(1)
