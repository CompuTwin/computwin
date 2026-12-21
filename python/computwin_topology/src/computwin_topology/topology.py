"""Configured topology interpretation, shared by runnable example workflows."""
from .models import NUMA_FACTS_FORMAT, UnsupportedDefinition, capture_from_facts, configured_identifier


def known(detail, key):
    if not isinstance(detail, dict) or not isinstance(detail.get('properties'), dict):
        raise ValueError('A component detail must contain a properties object')
    value = detail['properties'].get(key, {})
    if not isinstance(value, dict):
        raise ValueError(f'Invalid property record for {key}')
    return value.get('value') if value.get('state') == 'known' else None


def _numa_domains(definition, *, explicit_owner=False):
    """Interpret one consistent set of configured CPU/memory memberships."""
    details = definition.get('details')
    if not isinstance(details, list):
        raise ValueError('A machine capture must contain a details list')
    scope = definition.get('scope', {})
    if not isinstance(scope, dict):
        raise ValueError('A machine capture scope must be an object')
    owner = scope.get('owner')
    if owner is not None or explicit_owner:
        configured_identifier(owner, 'topology owner')
    domains, components, owners = {}, set(), set()
    for detail in details:
        kind = known(detail, 'component_kind')
        if kind is None:
            raise UnsupportedDefinition('Component kind is unknown')
        configured_identifier(kind, 'component_kind')
        membership_kind = {'cpu': 'cpu', 'core': 'cpu', 'memory': 'memory',
                           'memory_module': 'memory'}.get(kind)
        if membership_kind is None:
            continue
        domain = known(detail, 'configured_numa_domain_id')
        socket = known(detail, 'configured_numa_socket_id')
        if domain is None or socket is None:
            raise UnsupportedDefinition('CPU/memory domain membership is unknown')
        configured_identifier(domain, 'configured_numa_domain_id')
        configured_identifier(socket, 'configured_numa_socket_id')
        entity = detail.get('entity')
        if not isinstance(entity, dict):
            raise ValueError('A component detail must contain an entity object')
        component = configured_identifier(entity.get('component_id'), 'component identity')
        actual_owner = entity.get('owner_path')
        if actual_owner is not None or explicit_owner:
            configured_identifier(actual_owner, 'component owner')
            owners.add(actual_owner)
        if len(owners) > 1 or (owner is not None and actual_owner is not None and actual_owner != owner):
            raise UnsupportedDefinition('Select one explicit NUMA topology owner')
        if component in components:
            raise ValueError('A component has conflicting or duplicated membership')
        components.add(component)
        entry = domains.setdefault(domain, {'socket': socket, 'cpu': [], 'memory': []})
        if entry['socket'] != socket:
            raise UnsupportedDefinition('Conflicting socket membership')
        entry[membership_kind].append(component)
    if not domains or any(not d['cpu'] or not d['memory'] for d in domains.values()):
        raise UnsupportedDefinition('Each configured domain needs CPU and memory membership')
    return domains, owner


def _rack_devices(capture):
    """Deduplicate devices without silently choosing between conflicting facts."""
    details = capture.get('details')
    if not isinstance(details, list):
        raise ValueError('A machine capture must contain a details list')
    devices, facts = {}, {}
    for detail in details:
        kind = known(detail, 'node_kind')
        if kind is None:
            raise UnsupportedDefinition('Device compute classification is unknown')
        configured_identifier(kind, 'node_kind')
        path = configured_identifier(detail.get('entity', {}).get('path'), 'device identity')
        rack = None
        if kind == 'compute':
            rack = known(detail, 'rack_id')
            if rack is None:
                raise UnsupportedDefinition('Compute rack membership is unknown')
            configured_identifier(rack, 'rack_id')
        gpu_facts = None
        if kind == 'compute':
            gpu_facts = (_gpu_count(detail), _configured_hostname(detail))
        signature = kind, rack, gpu_facts
        if path in devices and facts[path] != signature:
            raise ValueError(f'Conflicting device classification, rack membership or configured GPU facts: {path}')
        devices.setdefault(path, detail)
        facts[path] = signature
    return devices


def _physical_cables(capture):
    """Deduplicate incident queries before deriving connectivity from their edges.

    A missing connections array was not captured. An empty list is a captured
    fabric with no cables, so each compute device stays its own domain.
    """
    if 'connections' not in capture:
        raise UnsupportedDefinition(
            'NVLink connections were not captured. Infer a plan only from a capture that includes a connections array.')
    connections = capture['connections']
    if not isinstance(connections, list):
        raise ValueError('connections must be a list')
    links, identities = {}, {}

    def endpoint(cable, end):
        connector = cable.get('connector_' + end)
        if not isinstance(connector, dict):
            raise ValueError('Physical cable connector must be an object')
        port = connector.get('port')
        if port is None:
            return None
        if not isinstance(port, dict):
            raise ValueError('Physical cable port must be an object or null')
        kind = port.get('kind')
        if kind == 'internal_port':
            # A cord or cable can end on a terminal of any part (a UPS, a PDU, a power inlet,
            # a board, a package, a die), named as the internal port it is (RT-ARCH-803).
            return (kind, configured_identifier(port.get('owner_path'), 'cable terminal owner'),
                    configured_identifier(port.get('component_id'), 'cable terminal component'),
                    configured_identifier(port.get('port'), 'cable terminal identity'))
        if kind == 'fabric_port':
            owner = configured_identifier(port.get('device_path'), 'cable device identity')
            banks = ('ports', 'nvlink_ports')
        elif kind == 'panel_port':
            owner = configured_identifier(port.get('panel_path'), 'cable panel identity')
            banks = ('front', 'back')
        else:
            raise ValueError('Physical cable endpoint must be an exact device port, panel port or part terminal')
        if port.get('bank') not in banks:
            raise ValueError('Physical cable endpoint has an invalid declared bank')
        path = configured_identifier(port.get('path'), 'cable port identity')
        return kind, owner, port['bank'], path


    for cable in connections:
        if cable['kind'] != 'physical_cable':
            continue
        identity = configured_identifier(cable.get('id'), 'cable identity')
        medium = configured_identifier(cable.get('medium'), 'cable medium')
        # A physical cable is undirected. Reversing its endpoint presentation or
        # adding unrelated query metadata must not create another link.
        signature = medium, frozenset(endpoint(cable, end) for end in ('a', 'b'))
        if identity in identities and identities[identity] != signature:
            raise ValueError(f'Conflicting physical cable records: {identity}')
        identities[identity] = signature
        links.setdefault(identity, cable)
    return list(links.values())


def placements(definition):
    """One cohesive domain operation: derive placements from known model facts."""
    if not isinstance(definition, dict):
        raise ValueError('A machine capture must be an object')
    if definition['strategy'] == 'numa':
        domains, _ = _numa_domains(definition)
        return [(domain, entry['socket'], tuple(entry['cpu'] + entry['memory']))
                for domain, entry in sorted(domains.items())]
    if definition['strategy'] == 'rack':
        result = []
        for detail in _rack_devices(definition).values():
            kind = known(detail, 'node_kind')
            if kind is None:
                raise UnsupportedDefinition('Device compute classification is unknown')
            if kind != 'compute':
                continue
            rack = known(detail, 'rack_id')
            if rack is None:
                raise UnsupportedDefinition('Compute rack membership is unknown')
            entity = detail['entity']['path']
            result.append((entity, rack, (entity,)))
        if not result:
            raise UnsupportedDefinition('No modeled compute devices in selected scope')
        return sorted(result)
    raise UnsupportedDefinition('Unsupported strategy')


def _gpu_count(detail):
    """Preserve an unknown GPU count; a compute device need not be a GPU."""
    count = known(detail, 'configured_gpu_count')
    if count is None:
        return None
    if not isinstance(count, int) or isinstance(count, bool) or count < 0:
        raise ValueError('configured_gpu_count must be a nonnegative integer when known')
    return count


def _configured_hostname(detail):
    value = known(detail, 'configured_hostname')
    if value is None:
        return None
    return configured_identifier(value, 'configured_hostname')


def _configured_cuda_ordinal(detail):
    value = known(detail, 'configured_cuda_ordinal')
    if value is None:
        return None
    if not isinstance(value, int) or isinstance(value, bool) or value < 0:
        raise ValueError('configured_cuda_ordinal must be a nonnegative integer when known')
    return value


def topology(capture, assumptions=None):
    """Group exact GPU endpoints using declared NVLink and explicit forwarding.

    Port connectivity is separate from GPU membership: a GPU never joins its
    ports into a switch. This is declared reachability, not observed capability.
    """
    if assumptions is not None:
        raise ValueError('GPU identities come from captured components, not side assumptions')
    physical = _physical_cables(capture)
    facts = gpu_facts(capture)
    devices = _gpu_devices(capture)
    components = {(d['entity']['owner_path'], d['entity']['component_id']): d
                  for d in capture['components']}
    units = {}
    for fact in facts:
        identity = fact['owner_path'], fact['component_id']
        detail = components[identity]
        if known(detail, 'logical_forwarding') is not None:
            raise ValueError(f'GPU endpoint cannot forward between ports: {identity}')
        units[identity] = {**fact,
            'hostname': _configured_hostname(detail) or _configured_hostname(devices[identity[0]]),
            'cuda_device': _configured_cuda_ordinal(detail)}

    def fabric_key(reference):
        if not isinstance(reference, dict) or reference.get('kind') != 'fabric_port':
            raise ValueError('NVLink endpoint must be an exact fabric_port reference')
        bank = reference.get('bank')
        if bank not in ('ports', 'nvlink_ports'):
            raise ValueError('Fabric port needs its exact native bank')
        return (configured_identifier(reference.get('device_path'), 'fabric port owner'), bank,
                configured_identifier(reference.get('path'), 'fabric port identity'))

    bindings = {}
    for relation in capture['connections']:
        if relation.get('kind') != 'fabric_binding':
            continue
        internal = relation.get('internal', {})
        if internal.get('kind') != 'internal_port':
            raise ValueError('Fabric binding must name an exact internal_port')
        identity = (configured_identifier(internal.get('owner_path'), 'internal port owner'),
                    configured_identifier(internal.get('component_id'), 'internal component identity'))
        if identity not in components or relation.get('owner_path') != identity[0]:
            raise ValueError(f'Fabric binding has an uncaptured or conflicting component owner: {identity}')
        key = fabric_key(relation.get('fabric_port'))
        if key[0] != identity[0]:
            raise ValueError('Fabric binding changes device ownership')
        port = (*identity, configured_identifier(internal.get('port'), 'internal port identity'))
        if key in bindings and bindings[key] != port:
            raise ValueError(f'Conflicting fabric bindings: {key}')
        bindings[key] = port

    links, signatures, adjacency = {}, {}, {}
    for relation in capture['connections']:
        if relation.get('kind') != 'logical_internal_link':
            continue
        identity = configured_identifier(relation.get('id'), 'logical link identity')
        if relation.get('direction') != 'bidirectional':
            raise UnsupportedDefinition(f'NVLink domain grouping needs bidirectional links: {identity}')
        endpoints = [fabric_key(relation.get(end)) for end in ('from', 'to')]
        signature = (frozenset(endpoints), relation.get('owner_path'), relation.get('mode'))
        if identity in signatures and signatures[identity] != signature:
            raise ValueError(f'Conflicting logical NVLink records: {identity}')
        signatures[identity] = signature
        if relation.get('mode', {}).get('protocol') != 'nvlink':
            continue
        links.setdefault(identity, relation)
        for endpoint in endpoints:
            if endpoint not in bindings:
                raise UnsupportedDefinition(f'Missing exact fabric_binding for NVLink endpoint {endpoint}')
        a, b = (bindings[endpoint] for endpoint in endpoints)
        adjacency.setdefault(a, set()).add(b)
        adjacency.setdefault(b, set()).add(a)

    forwarding_ports = {}
    for port in list(adjacency):
        identity = port[:2]
        if identity in units:
            if len(adjacency[port]) > 1:
                raise UnsupportedDefinition(f'GPU endpoint has multiple links without forwarding: {port}')
            continue
        detail = components[identity]
        forwarding = known(detail, 'logical_forwarding')
        if forwarding is None:
            raise UnsupportedDefinition(f'Missing logical_forwarding for {identity[0]}/{identity[1]}; recapture explicit component facts')
        if forwarding != 'all_ports' or known(detail, 'component_kind') != 'network_asic':
            raise UnsupportedDefinition(f'Unsupported logical_forwarding component: {identity}')
        forwarding_ports.setdefault(identity, []).append(port)
    for ports in forwarding_ports.values():
        first = ports[0]
        for port in ports[1:]:
            adjacency[first].add(port)
            adjacency[port].add(first)

    groups, visited = set(), set()
    for start in sorted(adjacency):
        if start in visited:
            continue
        pending, gpus = [start], set()
        while pending:
            port = pending.pop()
            if port in visited:
                continue
            visited.add(port)
            if port[:2] in units:
                gpus.add(port[:2])
            pending.extend(adjacency[port] - visited)
        if gpus:
            groups.add(frozenset(gpus))
    membership = {}
    for group in groups:
        for identity in group:
            if identity in membership:
                raise UnsupportedDefinition(f'Overlapping nonidentical GPU forwarding domains at {identity}; a disjoint placement partition is not established')
            membership[identity] = group
    groups.update(frozenset([identity]) for identity in units if identity not in membership)
    domains = [[units[identity] for identity in sorted(group)]
               for group in sorted(groups, key=lambda group: sorted(group))]
    return domains, [*physical, *links.values()]



def numa_facts(capture):
    """Project configured membership, without choosing any workload placement."""
    if not isinstance(capture, dict):
        raise ValueError('A machine capture must be an object')
    if 'format' in capture:
        # A view is input data, not evidence that every membership is usable.
        capture = capture_from_facts(capture)
    if capture.get('strategy') != 'numa':
        raise UnsupportedDefinition('Configured NUMA membership is required')
    domains, owner = _numa_domains(capture, explicit_owner=True)
    source = capture.get('source', {})
    if not isinstance(source, dict) or not isinstance(source.get('uri', ''), str):
        raise ValueError('Source URI must be a string')
    return {'format': NUMA_FACTS_FORMAT,
            'source_uri': source.get('uri', ''),
            'runtime_observed': False,
            'domains': [{'id': domain, 'socket': entry['socket'], 'owner': owner,
                         'cpus': sorted(entry['cpu']), 'memory': sorted(entry['memory'])}
                        for domain, entry in sorted(domains.items())]}


def _validate_rack_scope(capture, devices):
    scope = capture.get('scope', {})
    owner = configured_identifier(scope.get('owner'), 'rack/facility owner')
    members = scope.get('members', [owner])
    if not isinstance(members, list) or not members:
        raise ValueError('scope.members must contain exact rack identities')
    for member in members:
        configured_identifier(member, 'scope rack member')
    if len(set(members)) != len(members):
        raise ValueError('Duplicate scope rack member')
    observed, rows = set(), {}
    for path, detail in devices.items():
        rack = known(detail, 'rack_id')
        if rack not in members:
            raise ValueError('Captured device rack ownership conflicts with the selected scope')
        observed.add(rack)
        chain = known(detail, 'hierarchy_ancestry')
        if chain is None:
            if rack != owner:
                raise UnsupportedDefinition(f'Missing hierarchy_ancestry for scoped device {path}')
            continue
        if not isinstance(chain, list) or not chain:
            raise ValueError('Invalid hierarchy ancestry')
        expected, seen = path, set()
        for row in chain:
            node = configured_identifier(row.get('path'), 'hierarchy path')
            kind = configured_identifier(row.get('kind'), 'hierarchy kind')
            parent = row.get('parent_path')
            if parent is not None:
                configured_identifier(parent, 'hierarchy parent')
            if node != expected or node in seen:
                raise ValueError('Conflicting or cyclic hierarchy ancestry')
            signature = parent, kind
            if node in rows and rows[node] != signature:
                raise ValueError('Conflicting captured hierarchy parent or kind')
            rows[node] = signature
            seen.add(node)
            expected = parent
        if expected is not None:
            raise ValueError('Incomplete hierarchy ancestry')
        racks = [row['path'] for row in chain if row['kind'] == 'rack']
        if racks != [rack] or not any(row['path'] == owner and row['kind'] in
                ('rack','tray','topology_scope','row','plane','hall','datacenter','floor','campus','region') for row in chain):
            raise ValueError('Foreign rack or owner in captured hierarchy ancestry')
    if set(members) != observed:
        raise ValueError('scope.members includes a missing or foreign rack')


def _gpu_devices(capture):
    """Admit rack/facility scope or one exact device without inventing ancestry."""
    strategy = capture.get('strategy')
    if strategy == 'rack':
        devices = _rack_devices(capture)
        _validate_rack_scope(capture, devices)
        return devices
    if strategy != 'device':
        raise UnsupportedDefinition('GPU component facts require a rack or device capture')
    scope = capture.get('scope')
    if not isinstance(scope, dict) or 'members' in scope:
        raise ValueError('An exact device scope cannot declare rack members')
    owner = configured_identifier(scope.get('owner'), 'device scope owner')
    details = capture.get('details')
    if not isinstance(details, list) or len(details) != 1:
        raise ValueError('An exact device scope requires exactly one device')
    detail = details[0]
    entity = detail.get('entity', {})
    if entity.get('kind') != 'device' or entity.get('path') != owner:
        raise ValueError('Captured identity does not match the exact device scope')
    kind = known(detail, 'node_kind')
    if kind is None:
        raise UnsupportedDefinition('Device compute classification is unknown')
    configured_identifier(kind, 'node_kind')
    rack = detail['properties'].get('rack_id', {})
    if not isinstance(rack, dict):
        raise ValueError('Invalid property record for rack_id')
    if rack.get('state') == 'known':
        configured_identifier(rack.get('value'), 'rack_id')
    if kind == 'compute':
        _gpu_count(detail)
        _configured_hostname(detail)
    return {owner: detail}


def gpu_facts(capture, *, require_capacity=False):
    """Return exact authored GPU component facts, without slot/runtime inference.

    Device counts check completeness; they never synthesize GPU components.
    Unknown capacities remain None unless a caller requires complete capacities.
    """
    if not isinstance(require_capacity, bool):
        raise ValueError('require_capacity must be boolean')
    components = capture.get('components')
    if not isinstance(components, list):
        raise UnsupportedDefinition('Exact internal GPU components were not captured; use --include-components')
    devices = _gpu_devices(capture)
    compute = {owner: detail for owner, detail in devices.items()
               if known(detail, 'node_kind') == 'compute'}
    records, seen, counts = [], set(), {owner: 0 for owner in compute}
    for detail in components:
        entity = detail.get('entity', {})
        if entity.get('kind') != 'internal_component':
            raise ValueError('Captured component must have an internal_component identity')
        owner = configured_identifier(entity.get('owner_path'), 'component owner')
        component = configured_identifier(entity.get('component_id'), 'component identity')
        if owner not in devices:
            raise ValueError(f'Component has an uncaptured device owner: {owner}')
        identity = owner, component
        if identity in seen:
            raise ValueError(f'Duplicate component identity: {identity}')
        seen.add(identity)
        kind = known(detail, 'component_kind')
        if kind is None:
            raise UnsupportedDefinition(f'Unknown component_kind for {owner}/{component}')
        if kind not in ('gpu', 'gpu_package'):
            continue
        if owner not in compute:
            raise ValueError(f'GPU component owner is not a compute device: {owner}')
        counts[owner] += 1
        capacity = known(detail, 'capacity_bytes')
        if capacity is not None:
            # The native byte quantity uses a decimal string to avoid JSON's
            # floating-point integer limit. Do not coerce malformed numbers.
            if isinstance(capacity, str) and capacity.isascii() and capacity.isdecimal() and not capacity.startswith('0'):
                capacity = int(capacity)
            if type(capacity) is not int or not 0 < capacity <= 2**64 - 1:
                raise ValueError(f'Invalid GPU capacity_bytes for {owner}/{component}')
        if require_capacity and capacity is None:
            source = capture.get('source', {}).get('uri', '(source not recorded)')
            raise UnsupportedDefinition(f'Missing capacity_bytes for {owner}/{component} in {source}')
        socket = known(detail, 'configured_numa_socket_id')
        domain = known(detail, 'configured_numa_domain_id')
        for name, value in (('configured_numa_socket_id', socket), ('configured_numa_domain_id', domain)):
            if value is not None:
                configured_identifier(value, name)
        records.append({'owner_path': owner, 'component_id': component,
                        'rack_id': known(devices[owner], 'rack_id'),
                        'configured_numa_socket_id': socket,
                        'configured_numa_domain_id': domain,
                        'capacity_bytes': capacity,
                        'source_refs': (detail.get('evidence') or [{}])[0].get('source_refs', [])})
    for owner, detail in compute.items():
        expected = _gpu_count(detail)
        if expected is None:
            raise UnsupportedDefinition(f"Missing configured_gpu_count for {owner} in {capture.get('source', {}).get('uri', '(source not recorded)')}")
        if expected != counts[owner]:
            raise ValueError(f'Configured GPU count conflicts with exact components for {owner}')
    return sorted(records, key=lambda gpu: (gpu['owner_path'], gpu['component_id']))
