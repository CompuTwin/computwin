"""Configured domain-local LLM meshes and memory estimates; no target execution."""
from math import isfinite
from computwin_topology.models import UnsupportedDefinition
from computwin_topology.topology import topology


_REPLICA_RULE = (
    'A tensor-parallel group stays inside one connected NVLink domain. '
    'The degree is the largest head-compatible divisor that fits in the largest domain, '
    'including degree 1 when each exact GPU is its own domain. '
    'Pipeline parallelism stays 1. The group is not placed across domains.'
)


def _is_nvlink_cable(cable):
    """A physical cable is NVLink cabling when either end is an NVLink-bank port.

    The query contract's medium is the neutral specification medium (`copper`
    covers DAC, AEC and NVLink cabling alike), so the port bank decides.
    """
    return any(end and end.get('port') and end['port'].get('kind') == 'fabric_port'
               and end['port'].get('bank') == 'nvlink_ports'
               for end in (cable.get('connector_a'), cable.get('connector_b')))


def _placement_rule(degree, requested):
    rule = {
        'pipeline_parallelism': 1,
        'tensor_parallel_group_crosses_nvlink_domains': False,
        'when_a_replica_does_not_fit_one_domain': _REPLICA_RULE,
    }
    if degree is not None:
        rule['selected_tensor_parallel_degree'] = degree
        rule['degree_selection'] = (
            'requested' if requested else 'largest_head_compatible_degree_inside_one_connected_domain')
    return rule


def _launch_mapping(ranks):
    peers = {}
    for rank in ranks:
        peers.setdefault(rank['nvlink_domain'], []).append(rank['rank'])
    return {
        'format': 'computwin-launch-mapping-v1',
        'ranks': [{
            'rank': rank['rank'],
            'replica': rank['replica'],
            'tensor_rank': rank['tp_rank'],
            'host': rank['hostname'],
            'cuda_ordinal': rank['cuda_device'],
            'capacity_bytes': rank['capacity_bytes'],
            'rack_id': rank['rack_id'],
            'owner_path': rank['owner_path'],
            'component_id': rank['component_id'],
            'nvlink_domain': rank['nvlink_domain'],
            'shares_nvlink_domain_with': [other for other in peers[rank['nvlink_domain']] if other != rank['rank']],
        } for rank in ranks],
    }


def _estimate_capacity(assumptions):
    if not isinstance(assumptions, dict):
        raise ValueError('Assumptions must be an object')
    estimate = assumptions.get('gpu_memory_bytes')
    if estimate is None:
        return None
    if not isinstance(estimate, int) or isinstance(estimate, bool) or estimate < 1:
        raise ValueError('gpu_memory_bytes must be a positive integer when supplied')
    return estimate


def _configured_capacity(ranks):
    """A shared summary exists only when all selected ranks have equal known capacity."""
    values = {rank['capacity_bytes'] for rank in ranks}
    return next(iter(values)) if len(values) == 1 else None


def _decoder_dimensions(model):
    for field in ('hidden', 'vocab', 'layers', 'ffn', 'heads', 'kv_heads'):
        value = model.get(field)
        if not isinstance(value, int) or isinstance(value, bool) or value < 1:
            raise ValueError(f'{field} must be a positive integer')
    if model['hidden'] % model['heads'] or model['heads'] % model['kv_heads']:
        raise ValueError('Invalid attention dimensions')


def parameter_counts(model):
    _decoder_dimensions(model)
    h, v, layers = model['hidden'], model['vocab'], model['layers']
    kv_width = model['kv_heads'] * (h // model['heads'])
    # Untied embedding/output weights; bias-free attention/SwiGLU and RMSNorm.
    replicated = v * h + 2 * layers * h + h
    sharded = v * h + layers * (2 * h * h + 2 * h * kv_width + 3 * h * model['ffn'])
    return replicated, sharded


def plan_llm(capture, assumptions, model, mode, tp=None):
    """Process: derive domains, assign ranks, describe collectives, estimate memory."""
    if mode not in ('training', 'inference'):
        raise ValueError('Choose training or inference')
    _decoder_dimensions(model)
    for field in ('context_tokens', 'concurrent_sequences'):
        value = model.get(field)
        if not isinstance(value, int) or isinstance(value, bool) or value < 1:
            raise ValueError(f'{field} must be a positive integer')
    for field in ('weight_bytes', 'cache_bytes', 'gradient_bytes', 'optimizer_bytes',
                  'master_weight_bytes', 'training_activation_bytes',
                  'inference_activation_bytes', 'workspace_bytes'):
        value = model.get(field)
        if (not isinstance(value, (int, float)) or isinstance(value, bool)
                or not isfinite(value) or value < 0
                or (field in ('weight_bytes', 'cache_bytes') and value == 0)):
            raise ValueError(f'{field} must be a finite nonnegative size (weight/cache sizes must be positive)')
    if (model['hidden'] // model['heads']) % 2:
        raise ValueError('Rotary attention requires an even head width')
    requested = tp is not None
    try:
        domains, links = topology(capture)
    except UnsupportedDefinition as error:
        return {'status': 'unsupported', 'reason': str(error), 'placement_rule': _placement_rule(None, requested)}
    if tp is None:
        largest = max((len(domain) for domain in domains), default=0)
        candidates = [size for size in range(1, min(model['kv_heads'], largest) + 1)
                      if all(model[field] % size == 0 for field in ('heads', 'kv_heads', 'hidden', 'ffn', 'vocab'))]
        tp = max(candidates, default=1)
    if not isinstance(tp, int) or isinstance(tp, bool) or tp < 1:
        raise ValueError('Tensor parallel degree must be a positive integer')
    for field in ('heads', 'kv_heads', 'hidden', 'ffn', 'vocab'):
        if model[field] % tp:
            raise ValueError(f'{field} must divide across tensor-parallel ranks')
    groups, unused = [], []
    for domain_index, domain in enumerate(domains):
        complete = len(domain) // tp * tp
        for offset in range(0, complete, tp):
            groups.append({'domain': domain_index, 'devices': domain[offset:offset + tp]})
        unused.extend(domain[complete:])
    if not groups:
        return {'status': 'unsupported', 'reason': 'No connected domain contains the requested TP group',
                'domains': [len(d) for d in domains], 'unused_devices': unused,
                'placement_rule': _placement_rule(tp, requested)}
    ranks = []
    for replica, group in enumerate(groups):
        group['ranks'] = []
        for tensor_rank, device in enumerate(group['devices']):
            rank = len(ranks); group['ranks'].append(rank)
            ranks.append({'rank': rank, 'replica': replica, 'tp_rank': tensor_rank, **device,
                          'nvlink_domain': group['domain']})
    dp = [[group['ranks'][i] for group in groups] for i in range(tp)] if mode == 'training' else []
    replicated, sharded = parameter_counts(model)
    local_params = replicated + sharded / tp
    weights = local_params * model['weight_bytes']
    kv = 2 * model['layers'] * (model['kv_heads'] // tp) * (model['hidden'] // model['heads']) * model['cache_bytes'] * model['context_tokens'] * model['concurrent_sequences']
    memory = {'parameters_total': replicated + sharded, 'weights_per_gpu_bytes': weights,
              'replicated_parameters_per_gpu': replicated, 'kv_cache_per_gpu_bytes': kv if mode == 'inference' else 0,
              'gradients_per_gpu_bytes': local_params * model['gradient_bytes'] if mode == 'training' else 0,
              'optimizer_per_gpu_bytes': local_params * model['optimizer_bytes'] if mode == 'training' else 0,
              'master_weights_per_gpu_bytes': local_params * model['master_weight_bytes'] if mode == 'training' else 0,
              'activation_per_gpu_bytes': model['training_activation_bytes'] if mode == 'training' else model['inference_activation_bytes'],
              'workspace_per_gpu_bytes': model['workspace_bytes']}
    memory['estimated_total_per_gpu_bytes'] = sum(memory[k] for k in memory if k.endswith('_per_gpu_bytes'))
    # The assumptions file is an estimate input. It does not become the machine's capacity.
    memory['estimate_capacity_bytes'] = _estimate_capacity(assumptions)
    capacity = _configured_capacity(ranks)
    memory['configured_capacity_bytes'] = capacity
    memory['configured_remaining_bytes'] = None if capacity is None else capacity - memory['estimated_total_per_gpu_bytes']
    memory['devices'] = [{
        'rank': rank['rank'], 'owner_path': rank['owner_path'], 'component_id': rank['component_id'],
        'host': rank['hostname'], 'cuda_ordinal': rank['cuda_device'],
        'configured_capacity_bytes': rank['capacity_bytes'],
        'estimated_total_bytes': memory['estimated_total_per_gpu_bytes'],
        'configured_remaining_bytes': (None if rank['capacity_bytes'] is None
                                       else rank['capacity_bytes'] - memory['estimated_total_per_gpu_bytes']),
    } for rank in ranks]
    training_cross_domain = len({g['domain'] for g in groups}) > 1
    external = []
    for cable in links:
        if cable['kind'] != 'physical_cable' or _is_nvlink_cable(cable):
            continue
        ports = [cable[f'connector_{end}']['port'] for end in ('a', 'b')]
        if any(port and port['kind'] == 'fabric_port'
               and port['device_path'] in {rank['owner_path'] for rank in ranks} for port in ports):
            external.append({'id': cable['id'], 'ports': ports, 'medium': cable['medium']})
    return {'status': 'planned', 'mode': mode, 'source': capture['source'], 'snapshot': capture['snapshot'],
            'coverage': capture['coverage'], 'model': model, 'assumptions': assumptions,
            'mesh': {'dp' if mode == 'training' else 'replicas': len(groups), 'tp': tp, 'pp': 1},
            'placement_rule': _placement_rule(tp, requested),
            'launch_mapping': _launch_mapping(ranks),
            'rank_assignment': ranks, 'tensor_parallel_groups': groups, 'data_parallel_groups': dp,
            'unused_devices': unused, 'nvlink_domains_gpu_counts': [len(d) for d in domains],
            'communication': {'tp': 'Attention/MLP reductions within a declared NVLink component domain',
                              'pp': 'Pipeline parallelism stays 1. A replica that does not fit in one connected domain keeps the intra-domain degree, including degree 1, and is not split across domains.',
                              'dp': ('Gradient all-reduce across NVLink domains; external fabric required' if training_cross_domain else 'Gradient all-reduce within one NVLink domain') if mode == 'training' else 'Independent inference replicas; no gradient all-reduce',
                              'cross_domain_dp': mode == 'training' and training_cross_domain,
                              'unique_logical_nvlink_links': sum(c['kind'] == 'logical_internal_link' for c in links),
                              'unique_external_cables': sum(c['kind'] == 'physical_cable' and not _is_nvlink_cable(c) for c in links),
                              'external_tray_attachments': external,
                              'gradient_payload_per_gpu_bytes': memory['gradients_per_gpu_bytes'],
                              'bandwidth_bytes_per_second': None,
                              'runtime_interface_mapping': None},
            'memory': memory, 'execution': 'configuration_plan_not_target_execution',
            'unknown': ['Observed CUDA UUID/local-rank mapping', 'Observed memory and usable capacity',
                        'Effective collective bandwidth/latency', 'End-to-end external fabric routing',
                        'Target throughput and latency'],
            'estimate_notes': ['Placement units require exact GPU component identities; configured counts check completeness.',
                               'Connectivity follows exact fabric bindings, logical NVLink links, and explicitly authored ASIC forwarding. GPUs do not forward between ports.',
                               'gpu_memory_bytes is an estimate input. Per-device capacity and balances are in memory.devices; shared capacity/balance summaries exist only when all selected ranks have equal known capacity.',
                               'Activation and workspace values are authored inputs, not observations.',
                               'Host and CUDA ordinal stay null until captured explicitly; CUDA ordinal is component-specific.',
                               'Training uses replicated Adam state across DP; no optimizer/FSDP sharding is claimed.',
                               'Memory estimates never reject or throttle execution.']}
