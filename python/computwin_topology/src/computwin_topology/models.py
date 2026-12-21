"""Machine data, explicit loading boundary and passive fact mappings."""
from .storage import read_json

# The one portable NUMA facts format; any other is rejected, never converted (RT-ARCH-810).
NUMA_FACTS_FORMAT = 'computwin-numa-facts-v1'


class UnsupportedDefinition(ValueError):
    pass


def configured_identifier(value, field):
    """Configured identities are strings, never inferred from another value."""
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f'{field} must be a nonempty string')
    return value


def load_machine(path):
    """Read a saved native capture or the documented portable NUMA fact view."""
    machine = read_json(path)
    if not isinstance(machine, dict):
        raise ValueError('A machine capture must be a JSON object')
    # A native capture has no `format`; a document that names one is the facts view.
    return capture_from_facts(machine) if 'format' in machine else machine


def capture_from_facts(facts):
    """Map a passive, language-neutral view to native-style known properties."""
    if not isinstance(facts, dict):
        raise ValueError('Portable configured facts must be a JSON object')
    if facts.get('format') != NUMA_FACTS_FORMAT:
        raise ValueError(f"unsupported NUMA facts format: found {facts.get('format')}, "
                         f'accepted {NUMA_FACTS_FORMAT}')
    if facts.get('runtime_observed') is not False:
        raise ValueError('Portable configured facts require runtime_observed=false')
    if not isinstance(facts.get('source_uri'), str):
        raise ValueError('source_uri must be a string')
    domains = facts.get('domains')
    if not isinstance(domains, list):
        raise ValueError('domains must be a list of configured memberships')
    if not domains:
        raise UnsupportedDefinition('No configured NUMA domains')
    for domain in domains:
        if not isinstance(domain, dict):
            raise ValueError('Each configured domain must be an object')
        for field in ('id', 'socket', 'owner'):
            configured_identifier(domain.get(field), field)
        for field in ('cpus', 'memory'):
            if not isinstance(domain.get(field), list):
                raise ValueError(f'{field} must be a list of component identities')
            for name in domain[field]:
                configured_identifier(name, f'{field} component identity')
    owners = {domain['owner'] for domain in domains}
    if len(owners) != 1:
        raise UnsupportedDefinition('Select one explicit NUMA topology owner')
    ids = [domain['id'] for domain in domains]
    if len(set(ids)) != len(ids):
        raise ValueError('Duplicate configured domain identity')
    details, seen = [], set()
    for domain in domains:
        if not domain['cpus'] or not domain['memory']:
            raise UnsupportedDefinition('Each configured domain needs CPU and memory membership')
        for kind, names in [('cpu', domain['cpus']), ('memory', domain['memory'])]:
            for name in names:
                if name in seen:
                    raise ValueError('A component has conflicting or duplicated membership')
                seen.add(name)
                details.append({'entity': {'kind': 'internal_component', 'owner_path': domain['owner'], 'component_id': name},
                                'properties': {key: {'state': 'known', 'value': value} for key, value in [
                                    ('component_kind', kind), ('configured_numa_domain_id', domain['id']),
                                    ('configured_numa_socket_id', domain['socket'])]}})
    return {'strategy': 'numa', 'scope': {'owner': next(iter(owners))}, 'details': details,
            'source': {'uri': facts['source_uri']}, 'snapshot': {},
            'coverage': {'internal_topology': 'modeled', 'runtime': 'not_observed'}}
