"""Admit the source-bound mesh128 profile from native capture properties.

The Node and Python capture clients use CLI target sessions for paging and
snapshot verification. All hardware facts here come from the complete capture.
The chip ingress identifies the authored host multiplexer for discovery.
"""
from collections import defaultdict, deque
from dataclasses import dataclass
import hashlib
import itertools
import json
import re
from pathlib import Path

HALL_PROFILE_SHA256 = 'f184b98ad643afe8a14c15c1208b861c9872feb04f6daf7f40389f6404c06396'
PROFILE_SHA256 = 'fd5661986b3b6dac9a6f810570e622ce8ea440f0046498f8d2efefbe271738b2'


class DiscoveryError(ValueError):
    """Incomplete, inconsistent, or unsupported execution capability."""


def _canonical(value):
    return json.dumps(value, sort_keys=True, separators=(',', ':'), ensure_ascii=False, allow_nan=False)


def _digest(value):
    return 'sha256:' + hashlib.sha256(_canonical(value).encode()).hexdigest()


def _require(condition, message):
    if not condition:
        raise DiscoveryError(message)


def _text(value, label):
    _require(isinstance(value, str) and bool(value.strip()), f'missing {label}')
    return value


def _known(detail, name, required=True):
    prop = detail.get('properties', {}).get(name, {})
    if prop.get('state') == 'known':
        return prop.get('value')
    if required:
        raise DiscoveryError(f'missing capability: {name}')
    return None


def _valid_digest(value):
    return isinstance(value, str) and re.fullmatch(r'sha256:[0-9a-f]{64}', value) is not None


CAPTURE_EXPORTS = {'details': 'device', 'components': 'internal_component', 'connections': 'relation'}
EXPORT_FORMAT = 'computwin.target-export-jsonl.v1'


def validate_capture_receipts(capture):
    receipts = capture.get('capture_receipts', [])
    _require(len(receipts) == len(CAPTURE_EXPORTS) and {tuple(r['kinds']) for r in receipts} ==
             {(kind,) for kind in CAPTURE_EXPORTS.values()}, 'incomplete scoped capture receipts')
    for receipt in receipts:
        found, version = receipt.get('format'), receipt.get('version')
        _require(found == EXPORT_FORMAT and type(version) is int and version == 1,
                 f'unsupported target export format: found {found} version {version}, '
                 f'accepted {EXPORT_FORMAT} version 1')
        contract = receipt.get('query_contract_version')
        _require(type(contract) is int and contract == 1 and
                 receipt.get('snapshot_fingerprint') == capture['snapshot']['fingerprint'],
                 'capture receipt identity or snapshot mismatch')
    return {receipt['kinds'][0]: receipt for receipt in receipts}


def _check_provenance(capture):
    """Check internal consistency, not capture authenticity or artifact contents.

    Flat projections have a separate evidence digest. A term projection
    references rows in the sealed model at their owning addresses.
    """
    source = capture['source']
    _require(_valid_digest(source.get('sha256')), 'invalid source digest')
    _require(_valid_digest(capture['snapshot'].get('fingerprint')), 'invalid snapshot fingerprint')
    receipts = validate_capture_receipts(capture) if 'capture_receipts' in capture else {}
    references = {}

    def visit(value, projection):
        if isinstance(value, dict):
            if 'source_refs' in value:
                refs = value['source_refs']
                _require(isinstance(refs, list), 'invalid evidence source references')
                for ref in refs:
                    digest = ref.get('sha256')
                    _require(_valid_digest(digest), 'invalid evidence digest')
                    selector = ref.get('selector', {})
                    collection = _text(selector.get('collection'), 'evidence collection')
                    index = selector.get('index')
                    term = collection.startswith('term.')
                    if term:
                        _text(index, 'term evidence row key')
                        _require(isinstance(selector.get('path'), str), 'missing term evidence address')
                    else:
                        _require(type(index) is int and index >= 0, 'invalid evidence selector')
                    uri = ref.get('uri')
                    if 'evidence' in ref:
                        _require('uri' not in ref and ref['evidence'] == 'materialized' and
                                 (term or collection.startswith('materialized.')) and digest == projection,
                                 'evidence digest does not match the capture export')
                    else:
                        uri = _text(uri, 'evidence URI')
                        _require(uri not in references or references[uri] == digest,
                                 'contradictory evidence digests for one URI')
                        references[uri] = digest
                    if term:
                        _require(uri is None or uri == source['uri'], 'term evidence names a different source')
                    if term or uri == source['uri']:
                        _require(digest == source['sha256'], 'evidence contradicts captured source digest')
            for child in value.values():
                visit(child, projection)
        elif isinstance(value, list):
            for child in value:
                visit(child, projection)
    for collection, kind in CAPTURE_EXPORTS.items():
        receipt = receipts.get(kind)
        projection = None
        if receipt is not None:
            count = receipt.get('records')
            projection = receipt.get('evidence', {}).get('sha256')
            _require(receipt.get('complete') is True and type(count) is int and
                     count == len(capture[collection]) and _valid_digest(projection),
                     'capture export records or evidence are incomplete')
        visit(capture[collection], projection)
    for detail in capture['details']:
        ancestry = detail.get('properties', {}).get('hierarchy_ancestry', {})
        evidence, index = detail.get('evidence') or [], ancestry.get('evidence_index')
        refs = evidence[index].get('source_refs', []) if type(index) is int and 0 <= index < len(evidence) else []
        _require(any(
            ref['sha256'] == source['sha256'] and (
                (ref['selector']['collection'] == 'fabric.graph_hierarchy' and ref.get('uri') == source['uri']) or
                (ref['selector']['collection'] == 'term.graph_hierarchy' and
                 (ref.get('uri') == source['uri'] or ref.get('evidence') == 'materialized'))
            ) for ref in refs),
                 'hierarchy ancestry is not associated with the captured source model')


def _profile(hall=False):
    raw = Path(__file__).with_name('hall_execution_profile.json' if hall else 'execution_profile.json').read_bytes()
    profile = json.loads(raw)
    accepted = 'computwin.riscv-hall-execution-profile.v1' if hall else 'computwin.riscv-execution-profile.v1'
    found = profile.get('format') if isinstance(profile, dict) else None
    _require(found == accepted, f'unsupported execution profile format: found {found}, accepted {accepted}')
    _require(hashlib.sha256(raw).hexdigest() == (HALL_PROFILE_SHA256 if hall else PROFILE_SHA256), 'unsupported execution profile bytes')
    return profile


@dataclass(frozen=True)
class Core:
    hart: int
    x: int
    y: int
    component: str
    bank: str
    capacity_bytes: int


@dataclass(frozen=True)
class Chip:
    owner: str
    component: str
    board: str
    tray: str
    rack: str
    datacenter: str
    cores: tuple
    ingress_port: tuple
    # Exact directional adjacency (from hart, source port, to hart).
    mesh: tuple

    row: str = None
    hall: str = None

    @property
    def identity(self):
        return self.owner, self.component


@dataclass(frozen=True)
class Edge:
    a: tuple
    b: tuple
    kind: str
    source_id: str
    owner: str
    medium: str
    # Exact captured evidence or the pinned profile basis for configured forwarding.
    evidence_json: str


@dataclass(frozen=True)
class Switch:
    owner: str
    tier: str
    row: str
    hall: str
    rack: str


@dataclass(frozen=True)
class Inventory:
    chips: tuple
    edges: tuple
    source_json: str
    snapshot_json: str
    authority_json: str
    specification_hashes: tuple
    execution_profile_sha256: str
    chip_contract_sha256: str
    transport_semantics: str
    switches: tuple = ()


def discover_capture(capture, *, declared_cuts=()):
    """Return a frozen inventory from a supported native capture.

    Instance IDs are opaque. Sorting provides deterministic output only; hart
    coordinates come exclusively from the unique anchor and directional mesh.
    Every selected chip is admitted in full, with all 128 cores and local banks.
    """
    try:
        hall = any(_known(d, 'specification_id', False) in ('configured.riscv-hall.leaf.v1', 'configured.riscv-hall.spine.v1') for d in capture['details'])
        _require(hall or not declared_cuts, 'declared cuts require the hall profile')
        return _discover(capture, _profile(hall), hall, declared_cuts)
    except DiscoveryError:
        raise
    except (KeyError, TypeError, ValueError, IndexError) as error:
        raise DiscoveryError(f'malformed discovery capture: {error}') from error


def _discover(capture, profile, hall=False, declared_cuts=()):
    definitions = {}
    switch_rows = ()
    _require(capture.get('version') == 1,
             f"unsupported capture format: found {capture.get('version')}, accepted 1")
    _require(capture.get('coverage', {}).get('internal_topology') == 'modeled', 'internal topology not modeled')
    source = capture['source']; snapshot = capture['snapshot']; authority = capture['authority']
    _require(source.get('kind') == 'system_model', 'execution needs a sealed system-model capture')
    for key in ['sha256', 'uri', 'version']:
        _text(source.get(key), f'source {key}')
    for key in ['session_id', 'snapshot_id', 'fingerprint']:
        _text(snapshot.get(key), f'snapshot {key}')
    _require(authority.get('policy_satisfied') is True, 'capture authority policy is not satisfied')
    _check_provenance(capture)
    specs = {}; records = {}; devices = {}; hierarchy = {}

    def admit(detail):
        sid = _text(_known(detail, 'specification_id'), 'specification identity')
        expected = profile['specifications'].get(sid)
        _require(expected is not None, f'unsupported specification: {sid}')
        encoded = _text(_known(detail, 'specification'), 'canonical specification')
        definition = json.loads(encoded)
        digest = _digest(definition)
        _require(encoded == _canonical(definition), f'noncanonical specification: {sid}')
        _require(_known(detail, 'specification_sha256') == digest == expected['sha256'], f'specification hash mismatch: {sid}')
        _require(definition['id'] == sid, 'specification identity mismatch')
        if sid.startswith('riscv.mesh128.'):
            _require(definition['source']['revision'] == profile['source_revision'], 'unsupported RTL revision')
        definitions[sid] = definition
        specs[sid] = digest
        return sid, definition

    for detail in capture['details']:
        entity = detail['entity']; owner = _text(entity.get('path'), 'device identity')
        _require(entity.get('kind') == 'device' and owner not in devices, 'duplicate or invalid device identity')
        sid, definition = admit(detail)
        kind = _known(detail, 'node_kind')
        _require((kind, sid) in ([('compute', 'configured.riscv-demo.computer.v1'), ('switch', 'configured.riscv-hall.leaf.v1'), ('switch', 'configured.riscv-hall.spine.v1')] if hall else [('compute', 'configured.riscv-demo.computer.v1'), ('switch', 'configured.riscv-demo.switch.v1')]), 'unsupported device role')
        ancestry = _known(detail, 'hierarchy_ancestry')
        _require(isinstance(ancestry, list) and ancestry and ancestry[0]['path'] == owner, 'missing exact owner ancestry')
        _require([a['kind'] for a in ancestry] == ((['compute', 'tray', 'rack', 'row', 'hall', 'datacenter'] if kind == 'compute' else ['switch', 'rack', 'row', 'hall', 'datacenter']) if hall else (['compute', 'tray', 'rack', 'datacenter'] if kind == 'compute' else ['switch', 'rack', 'datacenter'])), 'unsupported physical containment')
        for index, node in enumerate(ancestry):
            path = _text(node['path'], 'hierarchy identity')
            _require(node['parent_path'] == (ancestry[index+1]['path'] if index+1 < len(ancestry) else None), 'broken hierarchy ancestry')
            _require(path not in hierarchy or hierarchy[path] == node, 'conflicting hierarchy identity')
            hierarchy[path] = node
        _require(len({n['path'] for n in ancestry}) == len(ancestry), 'cyclic hierarchy')
        devices[owner] = (kind, sid, ancestry)

    for detail in capture['components']:
        entity = detail['entity']; owner = _text(entity.get('owner_path'), 'component owner')
        cid = _text(entity.get('component_id'), 'component identity'); key = owner, cid
        _require(entity.get('kind') == 'internal_component' and key not in records, 'duplicate or invalid component identity')
        _require(owner in devices and devices[owner][0] == 'compute', 'uncaptured component owner')
        sid, definition = admit(detail)
        kind = _known(detail, 'component_kind')
        _require(kind == definition['kind'], 'component kind contradicts specification')
        parent = _known(detail, 'parent_component', False)
        if parent is not None:
            _text(parent, 'parent component')
        records[key] = {'kind': kind, 'sid': sid, 'spec': definition, 'parent': parent, 'detail': detail}

    for (owner, cid), record in records.items():
        parent = record['parent']
        if record['kind'] == 'board':
            _require(parent is None, 'board must be directly owned by its computer')
        else:
            _require((owner, parent) in records, 'missing parent component')
            parent_kind = records[owner, parent]['kind']
            allowed = record['spec']['containment']['allowed_parents']
            _require(not allowed or parent_kind in allowed, 'unsupported component parent kind')
        # Closed supported profile admits only board-owned demo adapters and
        # chip-owned core/bank/functional links, even if a generic spec is looser.
        expected_parent = ('cpu_package' if record['sid'].startswith('riscv.mesh128.') and record['kind'] != 'cpu_package' else 'board')
        if record['kind'] != 'board':
            _require(records[owner, parent]['kind'] == expected_parent, 'wrong execution component containment')

    for owner, (kind, _, _) in devices.items():
        if kind != 'compute': continue
        boards = [cid for (o, cid), r in records.items() if o == owner and r['kind'] == 'board']
        _require(len(boards) == 1, 'computer requires its complete single-board inventory')
        board = boards[0]
        owned = [r for (o, _), r in records.items() if o == owner and r['parent'] == board]
        chip_count = sum(r['kind'] == 'cpu_package' for r in owned)
        _require(chip_count in (1, 2), 'unsupported board chip population')
        _require(sum(r['kind'] == 'pcie_bridge' for r in owned) == chip_count and
                 sum(r['kind'] == 'pcie_root_complex' for r in owned) == 1 and
                 sum(r['kind'] == 'nic' for r in owned) == 1, 'incomplete board control/transport population')

    def endpoint(ref):
        if ref.get('kind') == 'internal_port':
            owner = _text(ref.get('owner_path'), 'port owner'); cid = _text(ref.get('component_id'), 'port component')
            name = _text(ref.get('port'), 'port identity')
            _require((owner, cid) in records, 'connection references an uncaptured component')
            terminals = {t['id'] for t in records[owner, cid]['spec']['terminals']}
            _require(name in terminals, 'connection references an unsupported terminal')
            return 'internal', owner, cid, name
        _require(ref.get('kind') == 'fabric_port', 'unsupported endpoint class')
        owner = _text(ref.get('device_path'), 'fabric owner')
        _require(owner in devices and ref.get('bank') == 'ports', 'unsupported fabric endpoint owner/bank')
        return 'fabric', owner, 'ports', _text(ref.get('path'), 'fabric port identity')

    semantic = {}; edges = []; incident = defaultdict(set); external_ends = defaultdict(set)
    attachment_incident = defaultdict(set); exports = {}
    def add(a, b, kind, source_id, owner='', medium='', evidence=None):
        _require(a != b, 'self-connected terminal')
        a, b = sorted((a, b))
        edges.append(Edge(a, b, kind, source_id, owner, medium, _canonical(evidence or {})))
        incident[a].add(b); incident[b].add(a)

    for relation in capture['connections']:
        kind = relation['kind']; owner = relation.get('owner_path', '')
        _require(kind in ['internal_link', 'fabric_link', 'fabric_binding', 'physical_cable'], 'unsupported connection semantics')
        identity = relation.get('id') if kind != 'fabric_binding' else _canonical(relation['fabric_port'])
        _text(identity, 'connection identity')
        key = kind, owner, identity
        normalized = {k: v for k, v in relation.items() if k != 'evidence'}
        if key in semantic:
            _require(semantic[key] == normalized, 'conflicting duplicate connection')
            continue
        semantic[key] = normalized
        if kind == 'physical_cable':
            continue  # checked against its logical fabric link below
        is_export = kind == 'internal_link' and relation.get('medium') == 'interface_export'
        if kind == 'fabric_binding':
            _require(relation.get('direction') == 'association', 'invalid fabric binding direction')
            a, b = endpoint(relation['internal']), endpoint(relation['fabric_port'])
            _require(a[0] == 'internal' and b[0] == 'fabric' and a[1] == b[1] == owner, 'fabric binding changes ownership')
            _require(records[a[1], a[2]]['sid'] == 'configured.riscv-demo.nic.v1' and a[3] == 'network0', 'unsupported fabric binding')
        else:
            _require(relation.get('direction') == 'bidirectional', 'unsupported directed transport')
            a, b = endpoint(relation['from']), endpoint(relation['to'])
            if kind == 'internal_link':
                _require(a[0] == b[0] == 'internal' and a[1] == b[1] == owner, 'internal attachment crosses owners')
                if is_export:
                    parent, child = records[owner, a[2]], records[owner, b[2]]
                    _require(child['parent'] == a[2], 'interface export changes component containment')
                    _require((parent['sid'], child['sid'], a[3], b[3]) in [
                        ('riscv.mesh128.chip.v1', 'riscv.mesh128.core.v1', 'ingress', 'ingress'),
                        ('configured.riscv-demo.board.v1', 'configured.riscv-demo.nic.v1', 'network0', 'network0')],
                        'unsupported interface export role')
                    _require(a not in exports, 'ambiguous wrapper interface export')
                    exports[a] = b
                else:
                    _require((records[a[1], a[2]]['kind'] == 'internal_link') != (records[b[1], b[2]]['kind'] == 'internal_link'), 'attachment must join one link terminal to one device terminal')
            else:
                _require(a[0] == b[0] == 'fabric', 'fabric link has nonfabric endpoint')
                external_ends[a].add(identity); external_ends[b].add(identity)
        add(a, b, kind, identity, owner, relation.get('medium', ''), relation.get('evidence'))
        if not is_export:
            attachment_incident[a].add(b); attachment_incident[b].add(a)

    _require(all(len(ids) == 1 for ids in external_ends.values()), 'fabric port has multiple cables')
    for (kind, owner, identity), relation in semantic.items():
        if kind == 'physical_cable':
            logical = semantic.get(('fabric_link', '', identity))
            _require(logical is not None, 'physical cable lacks captured logical relation')
            physical = {endpoint(relation['connector_a']['port']), endpoint(relation['connector_b']['port'])}
            _require(physical == {endpoint(logical['from']), endpoint(logical['to'])}, 'physical/logical cable attachment conflict')

    if hall:
        from hall_discovery import validate
        switch_rows = tuple(Switch(*row) for row in validate(devices, definitions, semantic, endpoint, declared_cuts, _require))

    # Capture only explicit attachment incidence before adding admitted forwarding.
    attachments = {p: frozenset(peers) for p, peers in attachment_incident.items()}
    for (owner, cid), record in records.items():
        if record['kind'] == 'board':
            exported = exports.get(('internal', owner, cid, 'network0'))
            _require(exported is not None and records[owner, exported[2]]['kind'] == 'nic', 'missing board NIC interface export')
    link_ends = {}
    for (owner, cid), record in records.items():
        if record['kind'] != 'internal_link':
            continue
        ports = [('internal', owner, cid, name) for name in ('a', 'b')]
        ends = []
        for port in ports:
            peers = attachments.get(port, ())
            _require(len(peers) == 1, 'internal link requires exactly one attachment per terminal')
            ends.append(next(iter(peers)))
        _require(ends[0] != ends[1], 'internal link connects one endpoint to itself')
        link_ends[owner, cid] = tuple(ends)
        add(*ports, 'profile_link_forwarding', cid, owner, record['spec']['internal_link']['protocol'], {'basis': 'pinned execution profile', 'specification_sha256': specs[record['sid']]})

    for port, peers in attachments.items():
        if port[0] == 'internal' and records[port[1], port[2]]['kind'] != 'internal_link':
            _require(len(peers) <= 1, 'point-to-point terminal has multiple attachments')
    for (owner, link), (a, b) in link_ends.items():
        sid = records[owner, link]['sid']
        if sid == 'configured.riscv-demo.pcie-link.v1':
            if records[owner, b[2]]['kind'] == 'pcie_root_complex': a, b = b, a
            root, peer = records[owner, a[2]], records[owner, b[2]]
            _require(root['kind'] == 'pcie_root_complex' and root['parent'] == peer['parent'], 'PCIe attachment requires same-board root')
            _require((a[3] == 'nic' and peer['kind'] == 'nic' and b[3] == 'pcie') or
                     (a[3] in ('chip0', 'chip1') and peer['kind'] == 'pcie_bridge' and b[3] == 'pcie'), 'incorrect PCIe adapter/root/NIC attachment')
        elif sid == 'configured.riscv-demo.host-link.v1':
            if records[owner, b[2]]['kind'] == 'pcie_bridge': a, b = b, a
            bridge, core = records[owner, a[2]], records[owner, b[2]]
            _require(bridge['kind'] == 'pcie_bridge' and a[3] == 'host' and core['kind'] == 'core' and b[3] == 'ingress', 'incorrect host adapter anchor attachment')
            _require(records[owner, core['parent']]['parent'] == bridge['parent'], 'host adapter crosses board ownership')

    chips = []
    for (owner, cid), record in records.items():
        if record['sid'] != 'riscv.mesh128.chip.v1':
            continue
        count = profile['shape']['cores']; nx = profile['shape']['x']; ny = profile['shape']['y']
        _require(_known(record['detail'], 'core_count') == count, 'unsupported chip core count')
        cores = {c for (o, c), r in records.items() if o == owner and r['parent'] == cid and r['kind'] == 'core'}
        banks = {c for (o, c), r in records.items() if o == owner and r['parent'] == cid and r['kind'] == 'memory_chip'}
        _require(len(cores) == len(banks) == count, 'incomplete chip core/bank population')
        mapped = {}; adjacent = {}; used_banks = set()
        for (o, edge_id), ends in link_ends.items():
            edge = records[o, edge_id]
            if o != owner or edge['parent'] != cid:
                continue
            a, b = ends
            if edge['sid'] == 'riscv.mesh128.bank-link.v1':
                if b[2] in cores:
                    a, b = b, a
                _require(a[2] in cores and a[3] == 'memory' and b[2] in banks and b[3] == 'memory', 'incorrect local bank attachment')
                _require(a[2] not in mapped and b[2] not in used_banks, 'ambiguous local bank mapping')
                capacity = _known(records[owner, b[2]]['detail'], 'capacity_bytes')
                _require(str(capacity) == str(profile['bank_bytes']), 'unsupported bank capacity')
                mapped[a[2]] = b[2]; used_banks.add(b[2])
            else:
                _require(edge['sid'] == 'riscv.mesh128.mesh-link.v1', 'unsupported chip-local relation')
                _require(a[2] in cores and b[2] in cores and (a[3], b[3]) in [('east', 'west'), ('west', 'east'), ('north', 'south'), ('south', 'north')], 'invalid directional mesh attachment')
                for end, peer in [(a, b), (b, a)]:
                    key = end[2], end[3]
                    _require(key not in adjacent, 'duplicate mesh terminal attachment')
                    adjacent[key] = peer[2]
        _require(set(mapped) == cores and used_banks == banks, 'incomplete local bank mapping')
        ingress = [('internal', owner, c, 'ingress') for c in cores if attachments.get(('internal', owner, c, 'ingress'))]
        _require(len(ingress) == 1 and len(attachments[ingress[0]]) == 1, 'missing or ambiguous chip discovery anchor')
        _require(exports.get(('internal', owner, cid, 'ingress')) == ingress[0], 'missing or inconsistent chip anchor interface export')
        anchor_peer = next(iter(attachments[ingress[0]]))
        _require(records[owner, anchor_peer[2]]['sid'] == 'configured.riscv-demo.host-link.v1', 'anchor is not attached through configured host adapter')
        coords = {ingress[0][2]: (0, 0)}; queue = deque(coords)
        while queue:
            core = queue.popleft(); x, y = coords[core]
            for direction, dx, dy in [('east', 1, 0), ('west', -1, 0), ('north', 0, 1), ('south', 0, -1)]:
                xy = x+dx, y+dy; inside = 0 <= xy[0] < nx and 0 <= xy[1] < ny
                peer = adjacent.get((core, direction))
                _require((peer is not None) == inside, 'missing or extra rectangular mesh edge')
                if peer is not None:
                    if peer in coords:
                        _require(coords[peer] == xy, 'inconsistent mesh coordinates')
                    else:
                        coords[peer] = xy; queue.append(peer)
        _require(set(coords) == cores and len(set(coords.values())) == count, 'mesh coordinate coverage mismatch')
        ancestry = devices[owner][2]
        core_rows = tuple(sorted((Core(y*nx+x, x, y, core, mapped[core], profile['bank_bytes']) for core, (x, y) in coords.items()), key=lambda c: c.hart))
        harts = {c.component: c.hart for c in core_rows}
        mesh = tuple(sorted((harts[core], direction, harts[peer]) for (core, direction), peer in adjacent.items()))
        chips.append(Chip(owner, cid, record['parent'], ancestry[1]['path'], ancestry[2]['path'], ancestry[-1]['path'], core_rows, ingress[0], mesh, ancestry[3]['path'] if hall else None, ancestry[4]['path'] if hall else None))
    _require(chips, 'no supported execution chips')
    _require(len({(c.owner, c.board) for c in chips}) == sum(r['kind'] == 'board' for r in records.values()), 'empty or ambiguous execution board')

    # Only the named, pinned demo adapter roles forward internally. CPU/core,
    # memory, board and package membership never grants transit between ports.
    forwarding = {'configured.riscv-demo.root.v1': ('chip0', 'chip1', 'nic'),
                  'configured.riscv-demo.bridge.v1': ('pcie', 'host'),
                  'configured.riscv-demo.nic.v1': ('pcie', 'network0')}
    for (owner, cid), record in records.items():
        for a, b in itertools.combinations(forwarding.get(record['sid'], ()), 2):
            add(('internal', owner, cid, a), ('internal', owner, cid, b), 'profile_adapter_forwarding', cid, owner, '', {'basis': 'configured demo adapter', 'specification_sha256': specs[record['sid']]})
    for owner, (kind, sid, ancestry) in devices.items():
        if kind == 'switch':
            ports = sorted(p for p in attachments if p[0] == 'fabric' and p[1] == owner)
            for a, b in itertools.combinations(ports, 2):
                add(a, b, 'profile_switch_forwarding', owner, owner, 'ethernet', {'basis': 'configured Ethernet switch', 'specification_sha256': specs[sid]})
    # A mesh alone does not make a chip programmable. Its configured host
    # anchor must reach its board NIC and every selected chip through this
    # explicit transport graph, including all bridge/root/link attachments.
    graph = defaultdict(set)
    for edge in edges:
        graph[edge.a].add(edge.b); graph[edge.b].add(edge.a)
    anchors = {chip.ingress_port for chip in chips}
    for chip in chips:
        reached = {chip.ingress_port}; queue = deque(reached)
        while queue:
            for peer in graph[queue.popleft()]:
                if peer not in reached:
                    reached.add(peer); queue.append(peer)
        _require(anchors <= reached, 'disconnected inter-chip transport')
        _require(any(p[0] == 'fabric' and p[1] == chip.owner for p in reached), 'chip host transport does not reach its board NIC')
        _require(any(p[0] == 'fabric' and devices[p[1]][0] == 'switch' for p in reached), 'chip transport does not reach the rack network')
    chips.sort(key=lambda c: c.identity)
    edges.sort(key=lambda e: (e.a, e.b, e.kind, e.owner, e.source_id))
    return Inventory(tuple(chips), tuple(edges), _canonical(source), _canonical(snapshot), _canonical(authority), tuple(sorted(specs.items())), 'sha256:'+(HALL_PROFILE_SHA256 if hall else PROFILE_SHA256), profile['chip_contract_sha256'], profile['transport_semantics'], switch_rows)
