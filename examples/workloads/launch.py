"""Describe local server recipes and unresolved execution wiring. Never start servers."""
from computwin_topology.models import UnsupportedDefinition, configured_identifier


def launch_commands(mapping, model, *, base_port=8000, ports=None):
    if isinstance(mapping, dict) and mapping.get('status') == 'unsupported':
        raise UnsupportedDefinition(mapping.get('reason', 'The mapping operation was unsupported'))
    if isinstance(mapping, dict) and mapping.get('status') == 'unavailable':
        raise ValueError(mapping.get('error', 'The mapping operation was unavailable'))
    if not isinstance(mapping, dict) or mapping.get('format') != 'computwin-launch-mapping-v1':
        found = mapping.get('format') if isinstance(mapping, dict) else None
        raise ValueError(f'unsupported launch mapping format: found {found}, '
                         'accepted computwin-launch-mapping-v1')
    configured_identifier(model, 'model')
    ranks = mapping.get('ranks')
    if not isinstance(ranks, list) or not ranks or not all(isinstance(rank, dict) for rank in ranks):
        raise ValueError('A launch mapping needs ranks')
    grouped = {}
    identities = set()
    devices = set()
    components = set()
    for rank in ranks:
        identity = _index(rank.get('rank'), 'rank')
        if identity in identities:
            raise ValueError('Each rank must occur once in the launch mapping')
        identities.add(identity)
        component = (configured_identifier(rank.get('owner_path'), 'GPU owner_path'),
                     configured_identifier(rank.get('component_id'), 'GPU component_id'))
        if component in components:
            raise ValueError(f'Duplicate exact GPU component in launch mapping: {component}')
        components.add(component)
        host, ordinal = _host(rank.get('host')), _ordinal(rank.get('cuda_ordinal'))
        if host is not None and ordinal is not None:
            device = (host, ordinal)
            if device in devices:
                raise ValueError(f'Duplicate GPU identity/ordinal across the launch mapping: {device}')
            devices.add(device)
        grouped.setdefault(_index(rank.get('replica'), 'replica'), []).append(rank)
    replicas = [_replica(replica, grouped[replica], model) for replica in sorted(grouped)]
    _endpoints(replicas, base_port, ports)
    result = {
        'format': 'computwin-launch-commands-v1',
        'status': 'ready' if all(replica['status'] == 'ready' for replica in replicas) else 'unsupported',
        'executed': False,
        'mapping': mapping,
        'replicas': replicas,
    }
    if result['status'] == 'unsupported':
        result['reason'] = 'One or more replicas have unknown or unsupported execution wiring; see replicas.'
    return result


def _replica(replica, ranks, model):
    ranks = sorted(ranks, key=lambda rank: _index(rank.get('tensor_rank'), 'tensor_rank'))
    if [rank['tensor_rank'] for rank in ranks] != list(range(len(ranks))):
        raise ValueError('tensor_rank values in a replica must be 0 through the group size')
    domains = {_index(rank.get('nvlink_domain'), 'nvlink_domain') for rank in ranks}
    if len(domains) != 1:
        raise ValueError('A tensor-parallel replica stays inside one nvlink domain')
    ordinals = [_ordinal(rank.get('cuda_ordinal')) for rank in ranks]
    hosts = [_host(rank.get('host')) for rank in ranks]
    known_identities = [(host, ordinal) for host, ordinal in zip(hosts, ordinals)
                        if host is not None and ordinal is not None]
    if len(set(known_identities)) != len(known_identities):
        raise ValueError('CUDA ordinal identities in one replica must be unique within each host')
    missing = [{'rank': rank['rank'], 'field': field}
               for rank, host, ordinal in zip(ranks, hosts, ordinals)
               for field, value in (('host', host), ('cuda_ordinal', ordinal)) if value is None]
    multi_host = len(set(host for host in hosts if host is not None)) > 1
    shared_host = hosts[0] if all(host == hosts[0] for host in hosts) else None
    result = {'replica': replica, 'hosts': hosts, 'execution_host': shared_host,
              'status': 'unsupported' if multi_host or missing else 'ready',
              'missing_inputs': missing, 'llama_cpp': None, 'vllm': None}
    if result['status'] == 'unsupported':
        result['reason'] = ('The multi-host executor is not implemented; retain the per-host mapping.'
                            if multi_host else 'A local recipe needs a known host and CUDA ordinal for every rank.')
        return result
    llama = ['llama-server', '-m', model]
    if len(ranks) == 1:
        llama.extend(['-sm', 'none'])
    else:
        llama.extend(['-sm', 'tensor', '-fa', 'on', '-ctk', 'f16', '-ctv', 'f16'])
    vllm = [
        'vllm', 'serve', model,
        '--tensor-parallel-size', str(len(ranks)),
        '--pipeline-parallel-size', '1',
    ]
    llama.extend(['-dev', ','.join(f'CUDA{ordinal}' for ordinal in ordinals)])
    vllm.extend(['--device-ids', ','.join(str(ordinal) for ordinal in ordinals),
                 '--distributed-executor-backend', 'mp'])
    split = _tensor_split(ranks)
    if split is not None:
        llama.extend(['-ts', split])
    result.update(llama_cpp=llama, vllm=vllm)
    return result


def _endpoints(replicas, base_port, ports):
    """Allocate recipe ports per configured host; availability is not observed."""
    _port(base_port)
    if ports is None:
        ports = {}
    if not isinstance(ports, dict):
        raise ValueError('ports must map replica integers to TCP port integers')
    by_id = {replica['replica']: replica for replica in replicas}
    used = {}

    def namespace(replica):
        host = replica['execution_host']
        # Unknown hosts cannot establish endpoint collisions with another replica.
        return ('host', host) if host is not None else ('unresolved', replica['replica'])

    for replica_id, port in ports.items():
        _index(replica_id, 'port replica')
        _port(port)
        if replica_id not in by_id:
            raise ValueError(f'Unknown replica in port override: {replica_id}')
        reserved = used.setdefault(namespace(by_id[replica_id]), set())
        if port in reserved:
            raise ValueError(f'Duplicate endpoint port {port} on one configured host')
        reserved.add(port)
    for replica in replicas:
        reserved = used.setdefault(namespace(replica), set())
        port = ports.get(replica['replica'])
        if port is None:
            port = base_port
            while port in reserved:
                port += 1
            _port(port)
            reserved.add(port)
        replica['endpoint'] = {'host': replica['execution_host'], 'port': port,
                               'selection': 'override' if replica['replica'] in ports else 'base_port',
                               'availability': 'not_checked'}
        if replica['status'] == 'ready':
            replica['llama_cpp'].extend(['--port', str(port)])
            replica['vllm'].extend(['--port', str(port)])


def _index(value, field):
    if not isinstance(value, int) or isinstance(value, bool) or value < 0:
        raise ValueError(f'{field} must be a nonnegative integer')
    return value


def _port(value):
    if not isinstance(value, int) or isinstance(value, bool) or not 1 <= value <= 65535:
        raise ValueError('A TCP port must be an integer from 1 through 65535')
    return value


def _host(value):
    return None if value is None else configured_identifier(value, 'host')


def _tensor_split(ranks):
    """Relative llama.cpp weights from known per-device capacity. Equal or unknown capacity is omitted."""
    if len(ranks) < 2:
        return None
    weights = []
    for rank in ranks:
        value = rank.get('capacity_bytes')
        if not isinstance(value, int) or isinstance(value, bool) or value < 1:
            return None
        weights.append(value)
    if len(set(weights)) < 2:
        return None
    return ','.join(str(value) for value in weights)


def _ordinal(value):
    if value is None:
        return None
    if isinstance(value, int) and not isinstance(value, bool) and value >= 0:
        return value
    raise ValueError('cuda_ordinal must be a nonnegative integer when present')
